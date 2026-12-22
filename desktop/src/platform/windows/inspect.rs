//! Read the accessible names of the proposed control with UI Automation.
//!
//! Queries run on one worker thread that owns the COM apartment. A caller
//! waits at most `ANSWER`, like on Linux. If the answer comes a little later,
//! the next attempt for the same control takes it. An application that stays
//! silent, or whose provider fails, leaves the control unread, which requires
//! approval. Only the proposed control is inspected, never the whole tree.
use super::{display, focus};
use crate::platform::hit_test::Labels;
use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Arc, LazyLock, Mutex, Weak,
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, POINT},
    System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
    UI::{
        Accessibility::{
            CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
            IUIAutomationElement, IUIAutomationTreeWalker, UIA_AutomationIdPropertyId,
            UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID,
            UIA_ControlTypePropertyId, UIA_HyperlinkControlTypeId, UIA_IsEnabledPropertyId,
            UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_ProcessIdPropertyId,
            UIA_SplitButtonControlTypeId, UIA_WindowControlTypeId,
        },
        WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetClassNameW, MSG, PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW,
            WindowFromPoint,
        },
    },
};
use windows::core::Interface;

// Time for an application to describe the control under a gesture.
const ANSWER: Duration = Duration::from_millis(55);
// A busy application often answers just after `ANSWER`. Asking again would
// restart the whole read. An older answer may describe a control that changed.
const FRESH: Duration = Duration::from_millis(250);
// Upper bounds for a provider call inside the worker, so a busy application
// frees it soon for the next question. Connecting to a process for the first
// time takes longer.
const CONNECTION_TIMEOUT_MS: u32 = 200;
const TRANSACTION_TIMEOUT_MS: u32 = 100;
// Toolkits often report an inner label instead of the button.
const ANCESTORS: usize = 6;
// The controls a click activates, as on Linux. Their containers say nothing
// about their effect, and each extra level is a call into a busy application.
const CONTROLS: [UIA_CONTROLTYPE_ID; 4] = [
    UIA_ButtonControlTypeId,
    UIA_SplitButtonControlTypeId,
    UIA_MenuItemControlTypeId,
    UIA_HyperlinkControlTypeId,
];
const TASKBARS: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

#[derive(Clone, Copy, PartialEq)]
enum Query {
    Point(POINT),
    Focused,
    TaskbarButton(POINT),
}

impl Query {
    fn kind(&self) -> &'static str {
        match self {
            Self::Point(_) => "point",
            Self::Focused => "focused",
            Self::TaskbarButton(_) => "taskbar",
        }
    }
}

enum Answer {
    Names(Vec<String>),
    // The provider failed or timed out.
    Unread,
    Item(Option<u64>),
}

struct Request {
    query: Query,
    asked: Instant,
    reply: Sender<Answer>,
    // Gone once nobody waits for the answer.
    wanted: Weak<()>,
}

/// A question the worker has not answered yet.
struct Pending {
    query: Query,
    asked: Instant,
    answer: Receiver<Answer>,
    _wanted: Arc<()>,
}

struct Questions {
    worker: Sender<Request>,
    pending: Mutex<Option<Pending>>,
}

static QUESTIONS: LazyLock<Option<Questions>> = LazyLock::new(|| {
    let (worker, requests) = mpsc::channel();
    thread::Builder::new()
        .name("OSKV UI Automation".into())
        .spawn(move || serve(&requests))
        .ok()?;
    Some(Questions::new(worker))
});

impl Questions {
    fn new(worker: Sender<Request>) -> Self {
        Self {
            worker,
            pending: Mutex::new(None),
        }
    }

    // None when the worker is unavailable or did not answer in time.
    fn ask(&self, query: Query) -> Option<Answer> {
        let pending = self.pending.lock().ok()?.take();
        let pending = pending.filter(|p| p.query == query && p.asked.elapsed() < FRESH);
        let resumed = pending.is_some();
        let question = pending.or_else(|| self.send(query))?;
        let deadline = (Instant::now() + ANSWER).min(question.asked + FRESH);
        match wait(&question.answer, deadline) {
            Ok(answer) => {
                if resumed {
                    let ms = question.asked.elapsed().as_millis();
                    timing!("OSKV accessibility · late answer used ms={ms}");
                }
                Some(answer)
            }
            Err(TryRecvError::Empty) => {
                *self.pending.lock().ok()? = Some(question);
                None
            }
            Err(TryRecvError::Disconnected) => None,
        }
    }

    fn send(&self, query: Query) -> Option<Pending> {
        let (reply, answer) = mpsc::channel();
        let asked = Instant::now();
        let wanted = Arc::new(());
        self.worker
            .send(Request {
                query,
                asked,
                reply,
                wanted: Arc::downgrade(&wanted),
            })
            .ok()?;
        Some(Pending {
            query,
            asked,
            answer,
            _wanted: wanted,
        })
    }

    fn forget(&self) {
        if let Ok(mut pending) = self.pending.lock() {
            *pending = None;
        }
    }
}

fn ask(query: Query) -> Option<Answer> {
    QUESTIONS.as_ref()?.ask(query)
}

/// An input can change any control. Never use an answer to a question asked
/// before it.
pub(super) fn forget() {
    if let Some(questions) = QUESTIONS.as_ref() {
        questions.forget();
    }
}

/// The automation objects of the worker thread.
struct Reader {
    automation: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    // Each element arrives with these properties in one cross-process call.
    cache: IUIAutomationCacheRequest,
    // Calls into the target application for the current query.
    calls: Cell<u32>,
}

impl Reader {
    fn new() -> Option<Self> {
        // SAFETY: the worker joins the multithreaded apartment for its
        // lifetime and creates every automation object in it.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
            if let Ok(timeouts) = automation.cast::<IUIAutomation2>() {
                let _ = timeouts.SetConnectionTimeout(CONNECTION_TIMEOUT_MS);
                let _ = timeouts.SetTransactionTimeout(TRANSACTION_TIMEOUT_MS);
            }
            let walker = automation.ControlViewWalker().ok()?;
            let cache = automation.CreateCacheRequest().ok()?;
            for property in [
                UIA_NamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_ProcessIdPropertyId,
                UIA_IsEnabledPropertyId,
                UIA_AutomationIdPropertyId,
                UIA_BoundingRectanglePropertyId,
            ] {
                cache.AddProperty(property).ok()?;
            }
            Some(Self {
                automation,
                walker,
                cache,
                calls: Cell::new(0),
            })
        }
    }

    fn at(&self, point: POINT) -> Option<IUIAutomationElement> {
        self.calls.set(self.calls.get() + 1);
        // SAFETY: COM calls on live objects owned by this worker.
        unsafe {
            self.automation
                .ElementFromPointBuildCache(point, &self.cache)
        }
        .ok()
    }

    /// Ok(None) at the top of the tree. Err if the provider failed.
    fn parent(&self, element: &IUIAutomationElement) -> Result<Option<IUIAutomationElement>, ()> {
        self.calls.set(self.calls.get() + 1);
        // SAFETY: COM calls on live objects owned by this worker.
        match unsafe { self.walker.GetParentElementBuildCache(element, &self.cache) } {
            Ok(parent) => Ok(Some(parent)),
            // windows-rs reports a null element as an error with no code.
            Err(error) if error.code().is_ok() => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn focused(&self) -> Option<IUIAutomationElement> {
        self.calls.set(self.calls.get() + 1);
        // SAFETY: COM calls on live objects owned by this worker.
        unsafe { self.automation.GetFocusedElementBuildCache(&self.cache) }.ok()
    }
}

fn serve(requests: &Receiver<Request>) {
    let Some(reader) = Reader::new() else {
        timing!("OSKV accessibility · unavailable");
        return;
    };
    for request in requests {
        let Request { query, asked, .. } = request;
        // Skip a question nobody waits for, so a slow application cannot
        // delay the answers about the next gesture.
        if request.wanted.strong_count() == 0 || asked.elapsed() >= FRESH {
            continue;
        }
        let started = Instant::now();
        let kind = query.kind();
        reader.calls.set(0);
        let answer = match query {
            Query::Point(point) => names_at(&reader, point).map_or(Answer::Unread, Answer::Names),
            Query::Focused => focused_name(&reader).map_or(Answer::Unread, Answer::Names),
            Query::TaskbarButton(point) => Answer::Item(taskbar_button(&reader, point)),
        };
        let late = asked.elapsed() > ANSWER;
        timing!(
            "OSKV accessibility · query={kind} ms={} calls={} failed={} late={late}",
            started.elapsed().as_millis(),
            reader.calls.get(),
            matches!(answer, Answer::Unread),
        );
        // The caller may have stopped waiting.
        let _ = request.reply.send(answer);
    }
}

// Keep the windows of this thread responsive while it waits. UI Automation
// first asks every window at the point, including the click-through halo that
// OSKV draws over the target. The final check of a gesture runs on the thread
// that owns the halo: if it only waited, each would wait for the other.
fn wait(answer: &Receiver<Answer>, deadline: Instant) -> Result<Answer, TryRecvError> {
    loop {
        match answer.try_recv() {
            Err(TryRecvError::Empty) if Instant::now() < deadline => {
                answer_sent_messages();
                thread::sleep(Duration::from_millis(1));
            }
            answered => return answered,
        }
    }
}

// Dispatch only messages sent by other threads. Input, shortcuts and paint
// requests stay queued for the event loop.
fn answer_sent_messages() {
    let mut message = MSG::default();
    // SAFETY: the pointer refers to a local MSG during the call. winit defers
    // events that arrive while it is already handling one.
    let _ = unsafe {
        PeekMessageW(
            &raw mut message,
            None,
            0,
            0,
            PM_NOREMOVE | PM_QS_SENDMESSAGE,
        )
    };
}

// None if the process cannot be read. OSKV's own controls are not external.
fn external(element: &IUIAutomationElement) -> Option<bool> {
    // SAFETY: a cached property read on a live element.
    let process = unsafe { element.CachedProcessId() }.ok()?;
    Some(process as u32 != std::process::id() && process != 0)
}

// The label of an element, empty if it has none. None if it cannot be read.
fn name(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: a cached property read on a live element.
    let name = unsafe { element.CachedName() }.ok()?.to_string();
    Some(if name.trim().is_empty() {
        String::new()
    } else {
        name
    })
}

fn kind(element: &IUIAutomationElement) -> Option<UIA_CONTROLTYPE_ID> {
    // SAFETY: a cached property read on a live element.
    unsafe { element.CachedControlType() }.ok()
}

fn is_window(element: &IUIAutomationElement) -> bool {
    kind(element) == Some(UIA_WindowControlTypeId)
}

/// The labels from the element under the point up to its control. None if
/// the application did not describe one of them.
fn names_at(reader: &Reader, point: POINT) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut element = reader.at(point)?;
    if !external(&element)? {
        return Some(names);
    }
    for _ in 0..=ANCESTORS {
        let kind = kind(&element)?;
        // Stop below the window so its title never counts as a label.
        if kind == UIA_WindowControlTypeId {
            break;
        }
        let label = name(&element)?;
        let decisive = crate::confirmation::Observed::from_label(&label).is_some();
        names.extend((!label.is_empty()).then_some(label));
        if decisive || CONTROLS.contains(&kind) {
            break;
        }
        match reader.parent(&element).ok()? {
            Some(parent) => element = parent,
            None => break,
        }
    }
    Some(names)
}

fn focused_name(reader: &Reader) -> Option<Vec<String>> {
    let element = reader.focused()?;
    if !external(&element)? {
        return Some(Vec::new());
    }
    let label = name(&element)?;
    Some((!label.is_empty()).then_some(label).into_iter().collect())
}

fn class(window: HWND) -> String {
    let mut buffer = [0u16; 64];
    // SAFETY: the buffer length bounds the write.
    let length = unsafe { GetClassNameW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap_or(0)])
}

// A single enabled button on a taskbar, identified by its kind, label and
// bounds. Pixels elsewhere on the screen do not change its identity.
fn taskbar_button(reader: &Reader, point: POINT) -> Option<u64> {
    // SAFETY: WindowFromPoint and GetAncestor accept any value.
    let root = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
    if !TASKBARS.contains(&class(root).as_str()) {
        return None;
    }
    let mut element = reader.at(point)?;
    for _ in 0..=ANCESTORS {
        // SAFETY: cached property reads on a live element.
        unsafe {
            if element.CachedControlType().ok()? == UIA_ButtonControlTypeId {
                if !element.CachedIsEnabled().ok()?.as_bool() {
                    return None;
                }
                let bounds = element.CachedBoundingRectangle().ok()?;
                let mut hash = DefaultHasher::new();
                (
                    name(&element)?,
                    element.CachedAutomationId().ok()?.to_string(),
                )
                    .hash(&mut hash);
                (bounds.left, bounds.top, bounds.right, bounds.bottom).hash(&mut hash);
                return Some(hash.finish());
            }
        }
        if is_window(&element) {
            return None;
        }
        element = reader.parent(&element).ok()??;
    }
    None
}

fn physical(point: (u32, u32)) -> Option<POINT> {
    Some(display::primary()?.to_physical(point))
}

fn labels(query: Query) -> Labels {
    match ask(query) {
        Some(Answer::Names(names)) => Labels {
            names,
            answered: true,
        },
        _ => {
            timing!("OSKV accessibility · unanswered");
            Labels {
                names: Vec::new(),
                answered: false,
            }
        }
    }
}

pub(in crate::platform) fn button_labels(point: (u32, u32)) -> Labels {
    match physical(point) {
        Some(point) => labels(Query::Point(point)),
        None => Labels::from(None),
    }
}

pub(in crate::platform) fn focused_labels() -> Labels {
    // Only the external window with the keyboard can hold the control.
    if focus::front().is_none() {
        return Labels::from(None);
    }
    labels(Query::Focused)
}

/// A taskbar button, like a macOS menu bar item or a GNOME dock button.
pub(crate) fn system_item(point: (u32, u32)) -> Option<u64> {
    match ask(Query::TaskbarButton(physical(point)?)) {
        Some(Answer::Item(item)) => item,
        _ => {
            timing!("OSKV accessibility · taskbar unanswered");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, FindWindowW, GetWindowRect, SW_SHOWNOACTIVATE, ShowWindow,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    };
    use windows::core::w;

    const HERE: Query = Query::Point(POINT { x: 10, y: 20 });
    const THERE: Query = Query::Point(POINT { x: 90, y: 20 });

    // Questions whose worker is the test itself.
    fn questions() -> (Questions, Receiver<Request>) {
        let (worker, requests) = mpsc::channel();
        (Questions::new(worker), requests)
    }

    fn answer(request: &Request, name: &str) {
        let _ = request.reply.send(Answer::Names(vec![name.into()]));
    }

    fn named(answer: Option<Answer>) -> Option<String> {
        match answer {
            Some(Answer::Names(names)) => names.into_iter().next(),
            _ => None,
        }
    }

    #[test]
    fn the_next_attempt_uses_an_answer_that_came_late() {
        let (questions, requests) = questions();
        assert!(questions.ask(HERE).is_none());
        answer(&requests.try_recv().unwrap(), "Delete");
        assert_eq!(named(questions.ask(HERE)).as_deref(), Some("Delete"));
        assert!(requests.try_recv().is_err(), "the control was read twice");
        // An answer is used once. The next check reads the control again.
        assert!(questions.ask(HERE).is_none());
        assert!(requests.try_recv().is_ok());
    }

    #[test]
    fn a_late_answer_never_describes_another_control() {
        let (questions, requests) = questions();
        assert!(questions.ask(HERE).is_none());
        let first = requests.try_recv().unwrap();
        assert!(questions.ask(THERE).is_none());
        assert_eq!(first.wanted.strong_count(), 0, "the worker can skip it");
        answer(&first, "Cancel");
        assert!(questions.ask(THERE).is_none());
        assert!(requests.try_recv().unwrap().query == THERE);
    }

    #[test]
    fn an_answer_from_before_an_input_or_too_old_is_dropped() {
        let (questions, requests) = questions();
        assert!(questions.ask(HERE).is_none());
        answer(&requests.try_recv().unwrap(), "Next");
        questions.forget();
        assert!(questions.ask(HERE).is_none());
        answer(&requests.try_recv().unwrap(), "Next");
        thread::sleep(FRESH);
        assert!(questions.ask(HERE).is_none());
        assert!(
            requests.try_recv().is_ok(),
            "the control was not read again"
        );
    }

    // As many attempts as a gesture makes before it gives up.
    fn described(point: POINT) -> bool {
        (0..4).any(|_| matches!(ask(Query::Point(point)), Some(Answer::Names(_))))
    }

    #[test]
    #[ignore = "requires an interactive desktop with a taskbar"]
    fn a_control_under_the_halo_is_read_from_the_thread_that_draws_it() {
        // SAFETY: Win32 calls on the taskbar and on a window of this thread.
        unsafe {
            let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).unwrap();
            let mut bounds = windows::Win32::Foundation::RECT::default();
            GetWindowRect(taskbar, &raw mut bounds).unwrap();
            let point = POINT {
                x: i32::midpoint(bounds.left, bounds.right),
                y: i32::midpoint(bounds.top, bounds.bottom),
            };
            assert!((0..5).any(|_| described(point)), "no taskbar to read");
            let halo = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                None,
                WS_POPUP,
                point.x - 20,
                point.y - 20,
                40,
                40,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = ShowWindow(halo, SW_SHOWNOACTIVATE);
            let read = described(point);
            DestroyWindow(halo).unwrap();
            assert!(read, "the taskbar button stayed unread");
        }
    }
}
