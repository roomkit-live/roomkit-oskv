//! A reply that OSKV does not use. Nothing in it is sent. The model learns why
//! and can answer again from a new image, except when the reply asked for a
//! deletion, a discard or a message: another try could drop that mark.
use roomkit_ai::StreamToolCall;
use roomkit_tools_foreground::gestures::catalog;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A tool that this request did not offer.
    Tool,
    /// A call that arrived cut or unreadable.
    Unreadable,
    /// The reply reached its limit before its end.
    Length,
    Arguments,
    /// `effect` and `target` are missing or disagree.
    Effect,
    /// A plan without steps, or with a gesture that needs its own image.
    Step,
    /// The end of the voice session, with something else.
    HangUp,
    /// The reply marked a consequence, but not in a form the user can approve.
    Sensitive,
}

impl Refusal {
    /// The telemetry event. It never holds text from the model.
    pub fn event(self) -> &'static str {
        match self {
            Self::Tool => "llm.refused.tool",
            Self::Unreadable => "llm.refused.unreadable",
            Self::Length => "llm.refused.length",
            Self::Arguments => "llm.refused.arguments",
            Self::Effect => "llm.refused.effect",
            Self::Step => "llm.refused.step",
            Self::HangUp => "llm.refused.hang_up",
            Self::Sensitive => "llm.refused.sensitive",
        }
    }
    /// The technical cause, for the error output.
    pub fn cause(self) -> &'static str {
        match self {
            Self::Tool => "refused, unknown tool",
            Self::Unreadable => "refused, incomplete call",
            Self::Length => "refused, too long",
            Self::Arguments => "refused, invalid arguments",
            Self::Effect => "refused, effect and target disagree",
            Self::Step => "refused, invalid plan",
            Self::HangUp => "refused, hang-up with something else",
            Self::Sensitive => "refused, sensitive gesture without a valid description",
        }
    }
    /// What the model reads before it answers again.
    pub(super) fn advice(self) -> &'static str {
        match self {
            Self::Tool => "It called a tool that does not exist. Use only the supplied tools.",
            Self::Unreadable => "Its call was incomplete. Send one complete call.",
            Self::Length => {
                "It was too long and was cut. Send a shorter one. For a drawing, give fewer strokes with fewer points now, and the rest in a later call."
            }
            Self::Arguments => {
                "Its arguments did not match the tool. Give every required argument and no other."
            }
            Self::Effect => {
                "effect and target did not agree. Give both. Leave target empty only when nothing is deleted, discarded or sent."
            }
            Self::Step => {
                "A plan holds only click, double_click, press and type. Send any other gesture on its own."
            }
            Self::HangUp => {
                "Ending the voice session must be the only call, without text. Do it only if the user asked to hang up."
            }
            Self::Sensitive => "It marked a consequence without a valid description.",
        }
    }
    /// Whether the model may answer again.
    pub fn recoverable(self) -> bool {
        self != Self::Sensitive
    }
}

/// Why a text cannot be typed. The log names it, and never holds the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFault {
    Empty,
    LineBreak,
    Control,
    Long,
}

impl TextFault {
    /// The fault of a text that its gesture refused.
    pub fn of(text: &str) -> Self {
        if text.trim().is_empty() {
            Self::Empty
        } else if text.contains(['\n', '\r']) {
            Self::LineBreak
        } else if text.len() > 1024 {
            Self::Long
        } else {
            Self::Control
        }
    }
    /// What the model reads before its next try.
    pub(super) fn advice(self) -> &'static str {
        match self {
            Self::Empty => "It was empty. For Return, Tab or a space, use press.",
            Self::LineBreak => {
                "It held a line break. Type one line in each call. Between two lines use press: return, or shift+return where Return sends."
            }
            Self::Control => {
                "It held a tab or another control character. Type the text around it in separate calls, and use press for a key."
            }
            Self::Long => "It was too long. Type it in shorter parts.",
        }
    }
}

/// The name of a gesture as OSKV knows it. An unknown name is text from the
/// model, so it stays out of the telemetry and the error output.
pub fn known(name: &str) -> Option<&'static str> {
    const OTHERS: [&str; 3] = [super::PLAN, super::HANG_UP, super::FILL];
    let gestures = catalog().iter().map(|tool| tool.definition().name.as_str());
    gestures.chain(OTHERS).find(|known| *known == name)
}

/// Whether a call marks a consequence, in any form. A value that OSKV does not
/// know counts too.
pub(super) fn marks_consequence(call: &StreamToolCall) -> bool {
    let marked = |effect: Option<&Value>| effect.is_some_and(|effect| effect != "normal");
    let steps = call.arguments.get("steps").and_then(Value::as_array);
    marked(call.arguments.get("effect"))
        || steps.is_some_and(|steps| steps.iter().any(|step| marked(step.get("effect"))))
}
