//! Faithful fakes for the injectable boundaries, shared with server and CLI tests.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use hotsheet_sync::LockExt;
use serde_json::{Value, json};

use crate::capability::{
    AttachmentLimits, BodyFormat, Capabilities, NotifierDescriptor, NotifierSource, SettingField,
    SettingKind,
};
use crate::http::{HttpRequest, HttpResponse, HttpTransport, classify, header_text};
use crate::notifier::{CommandRunner, DeliveryError, Notifier, ProcessOutput};
use crate::render::Rendered;
use crate::settings::Resolved;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCall {
    pub program: String,
    pub args: Vec<String>,
    pub stdin: Option<Vec<u8>>,
}

/// Records every command and returns one fixed outcome.
pub struct RecordingRunner {
    calls: Mutex<Vec<RunCall>>,
    output: ProcessOutput,
}

impl RecordingRunner {
    pub fn succeeding() -> RecordingRunner {
        RecordingRunner::with_output(ProcessOutput {
            success: true,
            code: Some(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    }

    pub fn failing(code: i32, stderr: &str) -> RecordingRunner {
        RecordingRunner::with_output(ProcessOutput {
            success: false,
            code: Some(code),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        })
    }

    pub fn with_output(output: ProcessOutput) -> RecordingRunner {
        RecordingRunner {
            calls: Mutex::new(Vec::new()),
            output,
        }
    }

    pub fn calls(&self) -> Vec<RunCall> {
        self.calls.lock_or_recover().clone()
    }
}

impl CommandRunner for RecordingRunner {
    fn run(
        &self,
        program: &str,
        args: &[String],
        stdin: Option<&[u8]>,
        _timeout: Duration,
    ) -> Result<ProcessOutput, DeliveryError> {
        self.calls.lock_or_recover().push(RunCall {
            program: program.into(),
            args: args.to_vec(),
            stdin: stdin.map(<[u8]>::to_vec),
        });
        Ok(self.output.clone())
    }
}

/// Records requests and replies with queued responses (the last one repeats).
pub struct FakeHttp {
    requests: Mutex<Vec<HttpRequest>>,
    replies: Mutex<Vec<Result<HttpResponse, String>>>,
}

impl FakeHttp {
    pub fn replying(status: u16, body: &str) -> FakeHttp {
        FakeHttp::sequence(vec![Ok(HttpResponse {
            status,
            body: body.into(),
        })])
    }

    pub fn unreachable() -> FakeHttp {
        FakeHttp::sequence(vec![Err("connection refused".into())])
    }

    pub fn sequence(replies: Vec<Result<HttpResponse, String>>) -> FakeHttp {
        FakeHttp {
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(replies),
        }
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock_or_recover().clone()
    }
}

impl HttpTransport for FakeHttp {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.requests.lock_or_recover().push(request.clone());
        let mut replies = self.replies.lock_or_recover();
        if replies.len() > 1 {
            replies.remove(0)
        } else {
            replies
                .first()
                .cloned()
                .unwrap_or_else(|| Err("no reply queued".into()))
        }
    }
}

/// The id of [`PushNotifier`].
pub const PUSH_NOTIFIER: &str = "push";
/// [`PushNotifier`]'s server when a channel names none.
pub const PUSH_DEFAULT_SERVER: &str = "https://push.example.test";

/// A provider-neutral HTTP notifier over an injectable transport, for the host's
/// dispatcher, administration and delivery-log tests (HS2-PT5ZYX). The first-party
/// notifiers live in `hotsheet-notifiers`, which the host crate does not depend on.
///
/// Its shape is a typical push service's: `server` (defaulted), a required `topic`, an
/// optional `token` secret sent as a bearer token, a `priority` choice and a `tags` list.
/// The rendered body is POSTed to `{server}/{topic}` with the title in a `Title` header, the status is classified like every
/// HTTP notifier's, and a JSON reply's `id` becomes the provider message id.
pub struct PushNotifier {
    descriptor: NotifierDescriptor,
    http: Arc<dyn HttpTransport>,
}

impl PushNotifier {
    pub fn with_transport(http: Arc<dyn HttpTransport>) -> PushNotifier {
        PushNotifier {
            descriptor: push_descriptor(),
            http,
        }
    }
}

/// A registry of one [`PushNotifier`] whose transport always answers 200, for validation
/// and administration tests that send nothing.
pub fn push_registry() -> crate::Registry {
    crate::Registry::with_builtins(
        vec![Arc::new(PushNotifier::with_transport(Arc::new(
            FakeHttp::replying(200, "{}"),
        )))],
        None,
        Arc::new(crate::notifier::LiveRunner),
    )
}

/// [`PushNotifier`]'s descriptor.
pub fn push_descriptor() -> NotifierDescriptor {
    NotifierDescriptor {
        id: PUSH_NOTIFIER.into(),
        display_name: "Test Push".into(),
        description: "Posts each message to a topic on an HTTP push server.".into(),
        capabilities: Capabilities {
            formats: vec![BodyFormat::Markdown, BodyFormat::Plain],
            max_title_bytes: 250,
            max_body_bytes: 4096,
            attachments: AttachmentLimits {
                max_count: 1,
                max_bytes: 1024 * 1024,
                max_total_bytes: 1024 * 1024,
                images_only: false,
            },
            priority: true,
            click_url: true,
            audio: false,
        },
        settings: vec![
            SettingField::new("server", "Server", SettingKind::String)
                .default_value(json!(PUSH_DEFAULT_SERVER)),
            SettingField::new("topic", "Topic", SettingKind::String).required(),
            SettingField::new("token", "Access Token", SettingKind::Secret),
            SettingField::new(
                "priority",
                "Priority",
                SettingKind::Choice {
                    choices: ["auto", "low", "high"].map(String::from).to_vec(),
                },
            )
            .default_value(json!("auto")),
            SettingField::new("tags", "Tags", SettingKind::List),
        ],
        source: NotifierSource::BuiltIn,
    }
}

impl Notifier for PushNotifier {
    fn descriptor(&self) -> &NotifierDescriptor {
        &self.descriptor
    }

    fn deliver(
        &self,
        _channel: &str,
        rendered: &Rendered,
        settings: &Resolved,
    ) -> Result<Option<String>, DeliveryError> {
        let server = settings
            .str("server")
            .unwrap_or(PUSH_DEFAULT_SERVER)
            .trim_end_matches('/');
        let topic = settings.str("topic").unwrap_or_default();
        let mut headers = Vec::new();
        if let Some(title) = rendered.title.as_deref().filter(|t| !t.is_empty()) {
            headers.push(("Title".to_string(), header_text(title)));
        }
        if let Some(token) = settings.str("token") {
            headers.push(("Authorization".to_string(), format!("Bearer {token}")));
        }
        let request = HttpRequest {
            method: "POST".into(),
            url: format!("{server}/{topic}"),
            headers,
            body: rendered.body.as_bytes().to_vec(),
        };
        let response = self
            .http
            .send(&request)
            .map_err(|e| DeliveryError::retryable(format!("could not reach push: {e}")))?;
        classify(&response, "push")?;
        Ok(serde_json::from_str::<Value>(&response.body)
            .ok()
            .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned)))
    }
}
