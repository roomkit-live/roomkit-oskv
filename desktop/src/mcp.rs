//! OSKV as an MCP server on stdio. An agent sends a command in plain words and
//! OSKV handles it like one typed in the bar. Only the person at the computer
//! can approve a gesture: nothing here can.
use crate::{cause::note, config::Result, planner::COMMAND_LIMIT};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
        Tool, ToolAnnotations,
    },
    service::{RequestContext, ServerInitializeError},
    transport::stdio,
};
use serde_json::{Value, json};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use tokio::sync::oneshot;

const TOOL: &str = "control_desktop";
const DESCRIPTION: &str = "Do something on the user's computer through its screen, mouse and keyboard. \
    Describe the result you want in plain words. OSKV looks at the screen, acts step by step and \
    replies with what it observed. Each command stands alone: name the application and give the exact \
    names and text every time. Send one command at a time. The user may have to approve gestures on \
    screen, so a command can take several minutes. If OSKV is already open, ask the user to quit it \
    first. OSKV does not use a terminal, handle secrets or make purchases.";
const BAD_COMMAND: &str = "Give `command` a text within the length set by the schema.";
const CLOSED: &str = "OSKV is closed.";
const STOPPED: &str = "Stopped at the computer before the end. Ask the user before trying again.";

/// A command of the agent, which waits for its outcome. Dropping it reports
/// that the command was stopped.
pub struct Call {
    pub command: String,
    reply: oneshot::Sender<Result<String>>,
}

impl Call {
    fn new(command: String) -> (Self, oneshot::Receiver<Result<String>>) {
        let (reply, outcome) = oneshot::channel();
        (Self { command, reply }, outcome)
    }

    pub fn finish(self, outcome: Result<String>) {
        let _ = self.reply.send(outcome);
    }

    /// The agent cancelled the command, or left.
    pub fn abandoned(&self) -> bool {
        self.reply.is_closed()
    }
}

/// The commands of the agent, in order.
pub struct Inbox {
    calls: Receiver<Call>,
    next: Option<Call>,
}

impl Inbox {
    fn new() -> (Sender<Call>, Self) {
        let (tx, calls) = channel();
        (tx, Self { calls, next: None })
    }

    /// Block until a command comes that `start` accepts, and keep it for
    /// `poll`. None once the agent has left.
    pub fn wait<T>(&mut self, start: impl Fn() -> Result<T>) -> Option<T> {
        loop {
            let call = self.calls.recv().ok()?;
            match start() {
                Ok(started) => {
                    self.next = Some(call);
                    return Some(started);
                }
                Err(reason) => call.finish(Err(reason)),
            }
        }
    }

    /// Disconnected once the agent has left.
    pub fn poll(&mut self) -> std::result::Result<Call, TryRecvError> {
        self.next.take().map_or_else(|| self.calls.try_recv(), Ok)
    }

    /// Return this command at the next `poll`.
    pub fn put_back(&mut self, call: Call) {
        self.next = Some(call);
    }

    #[cfg(test)]
    pub fn test(command: &str) -> (Sender<Call>, Self, oneshot::Receiver<Result<String>>) {
        let (tx, inbox) = Self::new();
        let (call, outcome) = Call::new(command.into());
        tx.send(call).unwrap();
        (tx, inbox, outcome)
    }
}

/// Answer the agent that started this process, until it closes stdin.
pub fn serve() -> Inbox {
    let (calls, inbox) = Inbox::new();
    crate::runtime().spawn(async {
        match Server(calls).serve(stdio()).await {
            Ok(session) => {
                let _ = session.waiting().await;
            }
            Err(ServerInitializeError::ConnectionClosed(_)) => {}
            // The error can quote the message of the agent.
            Err(_) => note("mcp · start", "unexpected first message"),
        }
    });
    inbox
}

struct Server(Sender<Call>);

impl Server {
    async fn run(&self, command: String) -> Result<String> {
        let (call, outcome) = Call::new(command);
        self.0.send(call).map_err(|_| CLOSED)?;
        outcome.await.unwrap_or(Err(STOPPED))
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("oskv", env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(vec![tool()]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, ErrorData> {
        if request.name != TOOL {
            return Err(ErrorData::invalid_params("Unknown tool.", None));
        }
        let outcome = match command(request.arguments.as_ref()) {
            // A cancellation drops `run`, and the window then stops the task.
            Some(command) => tokio::select! {
                outcome = self.run(command) => outcome,
                () = context.ct.cancelled() => Err("Command cancelled."),
            },
            None => Err(BAD_COMMAND),
        };
        let result = match outcome {
            Ok(reply) => CallToolResult::success(vec![ContentBlock::text(reply)]),
            Err(reason) => CallToolResult::error(vec![ContentBlock::text(reason)]),
        };
        Ok(result.into())
    }
}

fn tool() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {"command": {
            "type": "string",
            "description": "What to do, for example: Open TextEdit and write a two-line welcome note.",
            "minLength": 1,
            "maxLength": COMMAND_LIMIT,
        }},
        "required": ["command"],
        "additionalProperties": false,
    });
    let Value::Object(schema) = schema else {
        unreachable!()
    };
    Tool::new(TOOL, DESCRIPTION, schema).with_annotations(
        ToolAnnotations::with_title("Control the desktop")
            .read_only(false)
            .destructive(true)
            .idempotent(false)
            .open_world(true),
    )
}

fn command(arguments: Option<&JsonObject>) -> Option<String> {
    let text = arguments?.get("command")?.as_str()?.trim();
    (!text.is_empty() && text.chars().count() <= COMMAND_LIMIT).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::{RoleClient, service::RunningService};
    use std::time::Duration;

    type Agent = RunningService<RoleClient, ()>;

    async fn connect() -> (Agent, Inbox) {
        let (calls, inbox) = Inbox::new();
        let (near, far) = tokio::io::duplex(4096);
        tokio::spawn(async {
            let session = Server(calls).serve(far).await.unwrap();
            let _ = session.waiting().await;
        });
        (().serve(near).await.unwrap(), inbox)
    }

    fn request(arguments: Value) -> CallToolRequestParams {
        let Value::Object(arguments) = arguments else {
            panic!()
        };
        CallToolRequestParams::new(TOOL).with_arguments(arguments)
    }

    fn text(result: &CallToolResult) -> &str {
        &result.content[0].as_text().unwrap().text
    }

    async fn until<T>(mut check: impl FnMut() -> Option<T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(value) = check() {
                    return value;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn one_tool_takes_a_command_and_returns_the_reply_or_the_reason() {
        let (agent, mut inbox) = connect().await;
        let server = agent.peer_info().unwrap().server_info.clone();
        assert_eq!(server.unwrap().name, "oskv");
        let tools = agent.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, TOOL);
        let hints = tools[0].annotations.as_ref().unwrap();
        assert_eq!(hints.destructive_hint, Some(true));

        for outcome in [Ok("The note is open."), Err("Gesture cancelled.")] {
            let call = agent.call_tool(request(json!({"command": "  Open the note\n"})));
            let answer = async {
                let call = until(|| inbox.poll().ok()).await;
                assert_eq!(call.command, "Open the note");
                call.finish(outcome.map(str::to_owned));
            };
            let (result, ()) = tokio::join!(call, answer);
            let result = result.unwrap();
            assert_eq!(result.is_error == Some(true), outcome.is_err());
            assert_eq!(text(&result), outcome.unwrap_or_else(|reason| reason));
        }
    }

    #[tokio::test]
    async fn a_missing_empty_or_oversized_command_never_reaches_the_window() {
        let (agent, mut inbox) = connect().await;
        for arguments in [
            json!({}),
            json!({"command": 7}),
            json!({"command": " \n"}),
            json!({"command": "é".repeat(COMMAND_LIMIT + 1)}),
        ] {
            let result = agent.call_tool(request(arguments)).await.unwrap();
            assert_eq!(result.is_error, Some(true));
            assert_eq!(text(&result), BAD_COMMAND);
        }
        assert!(
            agent
                .call_tool(CallToolRequestParams::new("other"))
                .await
                .is_err()
        );
        assert!(matches!(inbox.poll(), Err(TryRecvError::Empty)));
    }

    #[tokio::test]
    async fn stopping_at_the_computer_answers_the_agent_and_its_cancellation_stops_the_task() {
        let (agent, mut inbox) = connect().await;
        let call = agent.call_tool(request(json!({"command": "Wait"})));
        let stop = async { drop(until(|| inbox.poll().ok()).await) };
        let (result, ()) = tokio::join!(call, stop);
        assert_eq!(text(&result.unwrap()), STOPPED);

        let mut call = Box::pin(agent.call_tool(request(json!({"command": "Wait"}))));
        let running = tokio::select! {
            _ = &mut call => panic!(),
            running = until(|| inbox.poll().ok()) => running,
        };
        assert!(!running.abandoned());
        drop(call);
        until(|| running.abandoned().then_some(())).await;
    }

    #[tokio::test]
    async fn the_inbox_closes_when_the_agent_leaves() {
        let (agent, mut inbox) = connect().await;
        agent.cancel().await.unwrap();
        until(|| matches!(inbox.poll(), Err(TryRecvError::Disconnected)).then_some(())).await;
        assert!(inbox.wait(|| Ok(())).is_none());
    }

    #[test]
    fn a_refused_start_answers_and_waits_for_the_next_command() {
        let (calls, mut inbox, mut refused) = Inbox::test("first");
        let (second, mut waiting) = Call::new("second".into());
        calls.send(second).unwrap();
        let busy = std::cell::Cell::new(true);
        let started = inbox.wait(|| {
            if busy.replace(false) {
                Err("OSKV is already open.")
            } else {
                Ok(1)
            }
        });
        assert_eq!(started, Some(1));
        assert_eq!(refused.try_recv(), Ok(Err("OSKV is already open.")));
        assert!(waiting.try_recv().is_err());
        assert_eq!(inbox.poll().unwrap().command, "second");
    }
}
