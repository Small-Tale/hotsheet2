//! Conversions between the notifier contract (`notifier.proto`) and this crate's types.
//! Both directions are exact: a descriptor, rendered message or resolved settings survive
//! a round trip unchanged, so a plugin delivers what the host would have delivered.

use std::collections::{BTreeMap, HashMap};

use hotsheet_plugin_protocol::v1;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::capability::{
    AttachmentLimits, BodyFormat, Capabilities, NotifierDescriptor, NotifierSource, SettingField,
    SettingKind,
};
use crate::config::ViewRef;
use crate::message::{Attachment, TicketFacts};
use crate::render::Rendered;
use crate::settings::Resolved;

/// The serde wire name of a unit enum value (`markdown`, `ticket.status_changed`, `info`).
fn wire_name<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(name)) => name,
        // Every caller passes a unit enum whose serde form is a string.
        _ => String::new(),
    }
}

fn parse_name<T: DeserializeOwned>(what: &str, name: &str) -> Result<T, String> {
    serde_json::from_value(Value::String(name.to_string()))
        .map_err(|_| format!("unknown {what} {name:?}"))
}

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn size(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

fn kind_name(kind: &SettingKind) -> &'static str {
    match kind {
        SettingKind::String => "string",
        SettingKind::List => "list",
        SettingKind::Number => "number",
        SettingKind::Bool => "bool",
        SettingKind::Choice { .. } => "choice",
        SettingKind::Secret => "secret",
    }
}

fn setting_field(field: &SettingField) -> v1::NotifierSettingField {
    v1::NotifierSettingField {
        key: field.key.clone(),
        label: field.label.clone(),
        kind: kind_name(&field.kind).to_string(),
        choices: match &field.kind {
            SettingKind::Choice { choices } => choices.clone(),
            _ => Vec::new(),
        },
        required: field.required,
        default_json: field.default.as_ref().map(Value::to_string),
        help: field.help.clone(),
    }
}

fn parse_setting_field(field: &v1::NotifierSettingField) -> Result<SettingField, String> {
    let kind = match field.kind.as_str() {
        "string" => SettingKind::String,
        "list" => SettingKind::List,
        "number" => SettingKind::Number,
        "bool" => SettingKind::Bool,
        "choice" => SettingKind::Choice {
            choices: field.choices.clone(),
        },
        "secret" => SettingKind::Secret,
        other => {
            return Err(format!(
                "setting {:?} has unknown kind {other:?}",
                field.key
            ));
        }
    };
    let default = field
        .default_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| format!("setting {:?} has a malformed default", field.key))?;
    Ok(SettingField {
        key: field.key.clone(),
        label: field.label.clone(),
        kind,
        required: field.required,
        default,
        help: field.help.clone(),
    })
}

fn capabilities(caps: &Capabilities) -> v1::NotifierCapabilities {
    v1::NotifierCapabilities {
        formats: caps.formats.iter().map(wire_name).collect(),
        max_title_bytes: count(caps.max_title_bytes),
        max_body_bytes: count(caps.max_body_bytes),
        attachments: Some(v1::NotifierAttachmentLimits {
            max_count: count(caps.attachments.max_count),
            max_bytes: count(caps.attachments.max_bytes),
            max_total_bytes: count(caps.attachments.max_total_bytes),
            images_only: caps.attachments.images_only,
        }),
        priority: caps.priority,
        click_url: caps.click_url,
        audio: caps.audio,
    }
}

fn parse_capabilities(caps: &v1::NotifierCapabilities) -> Result<Capabilities, String> {
    let formats = caps
        .formats
        .iter()
        .map(|format| parse_name::<BodyFormat>("body format", format))
        .collect::<Result<Vec<_>, _>>()?;
    if formats.is_empty() {
        return Err("no body format is accepted".into());
    }
    let attachments = caps
        .attachments
        .as_ref()
        .map_or(AttachmentLimits::NONE, |a| AttachmentLimits {
            max_count: size(a.max_count),
            max_bytes: size(a.max_bytes),
            max_total_bytes: size(a.max_total_bytes),
            images_only: a.images_only,
        });
    Ok(Capabilities {
        formats,
        max_title_bytes: size(caps.max_title_bytes),
        max_body_bytes: size(caps.max_body_bytes),
        attachments,
        priority: caps.priority,
        click_url: caps.click_url,
        audio: caps.audio,
    })
}

/// A notifier's description as the plugin advertises it.
pub(super) fn description(descriptor: &NotifierDescriptor) -> v1::NotifierDescription {
    v1::NotifierDescription {
        id: descriptor.id.clone(),
        display_name: descriptor.display_name.clone(),
        description: descriptor.description.clone(),
        capabilities: Some(capabilities(&descriptor.capabilities)),
        settings: descriptor.settings.iter().map(setting_field).collect(),
    }
}

/// The host's descriptor for an advertised notifier, listed as coming from `source`.
pub(super) fn descriptor(
    description: &v1::NotifierDescription,
    source: NotifierSource,
) -> Result<NotifierDescriptor, String> {
    if !crate::external::valid_id(&description.id) {
        return Err(format!(
            "notifier id {:?} must be lowercase letters, digits, '-' or '_'",
            description.id
        ));
    }
    let capabilities = description
        .capabilities
        .as_ref()
        .ok_or_else(|| format!("notifier {:?} declares no capabilities", description.id))
        .and_then(|caps| {
            parse_capabilities(caps)
                .map_err(|error| format!("notifier {:?}: {error}", description.id))
        })?;
    let settings = description
        .settings
        .iter()
        .map(parse_setting_field)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("notifier {:?}: {error}", description.id))?;
    Ok(NotifierDescriptor {
        id: description.id.clone(),
        display_name: description.display_name.clone(),
        description: description.description.clone(),
        capabilities,
        settings,
        source,
    })
}

fn ticket(facts: &TicketFacts) -> v1::NotifierTicket {
    v1::NotifierTicket {
        slug: facts.slug.clone(),
        title: facts.title.clone(),
        status: facts.status.clone(),
        previous_status: facts.previous_status.clone(),
        category: facts.category.clone(),
        priority: facts.priority.clone(),
        tags: facts.tags.clone(),
        views: facts
            .views
            .iter()
            .map(|view| v1::NotifierViewRef {
                checkout: view.checkout.clone(),
                view: view.view.clone(),
            })
            .collect(),
    }
}

fn parse_ticket(ticket: &v1::NotifierTicket) -> TicketFacts {
    TicketFacts {
        slug: ticket.slug.clone(),
        title: ticket.title.clone(),
        status: ticket.status.clone(),
        previous_status: ticket.previous_status.clone(),
        category: ticket.category.clone(),
        priority: ticket.priority.clone(),
        tags: ticket.tags.clone(),
        views: ticket
            .views
            .iter()
            .map(|view| ViewRef {
                checkout: view.checkout.clone(),
                view: view.view.clone(),
            })
            .collect(),
    }
}

/// The rendered message as the contract carries it.
pub(super) fn message(rendered: &Rendered) -> v1::NotifierMessage {
    v1::NotifierMessage {
        event: rendered.event.as_str().to_string(),
        severity: rendered.severity.as_str().to_string(),
        title: rendered.title.clone(),
        body: rendered.body.clone(),
        format: wire_name(&rendered.format),
        plain_alternative: rendered.plain_alternative.clone(),
        url: rendered.url.clone(),
        attachments: rendered
            .attachments
            .iter()
            .map(|attachment| v1::NotifierAttachment {
                name: attachment.name.clone(),
                content_type: attachment.content_type.clone(),
                data: attachment.bytes.clone(),
            })
            .collect(),
        project: rendered.project.clone(),
        project_name: rendered.project_name.clone(),
        ticket: rendered.ticket.as_ref().map(ticket),
        truncated: rendered.truncated,
        omitted_attachments: count(rendered.omitted_attachments),
    }
}

/// The rendered message a plugin delivers. Errors name the field, never its contents.
pub(super) fn rendered(message: &v1::NotifierMessage) -> Result<Rendered, String> {
    Ok(Rendered {
        event: parse_name("event", &message.event)?,
        severity: parse_name("severity", &message.severity)?,
        title: message.title.clone(),
        body: message.body.clone(),
        format: parse_name("body format", &message.format)?,
        plain_alternative: message.plain_alternative.clone(),
        url: message.url.clone(),
        attachments: message
            .attachments
            .iter()
            .map(|attachment| Attachment {
                name: attachment.name.clone(),
                content_type: attachment.content_type.clone(),
                bytes: attachment.data.clone(),
            })
            .collect(),
        project: message.project.clone(),
        project_name: message.project_name.clone(),
        ticket: message.ticket.as_ref().map(parse_ticket),
        truncated: message.truncated,
        omitted_attachments: size(message.omitted_attachments),
    })
}

/// Resolved settings as JSON-encoded values.
pub(super) fn settings(resolved: &Resolved) -> HashMap<String, String> {
    resolved
        .0
        .iter()
        .map(|(key, value)| (key.clone(), value.to_string()))
        .collect()
}

/// Resolved settings from JSON-encoded values. The error names the key, never the value.
pub(super) fn resolved(settings: &HashMap<String, String>) -> Result<Resolved, String> {
    settings
        .iter()
        .map(|(key, value)| {
            serde_json::from_str(value)
                .map(|value| (key.clone(), value))
                .map_err(|_| format!("setting {key:?} is not JSON-encoded"))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()
        .map(Resolved)
}

/// The resolved credential values among `resolved`: the string values of the secret
/// fields in `fields`.
pub(super) fn secret_values<'a>(fields: &[SettingField], resolved: &'a Resolved) -> Vec<&'a str> {
    fields
        .iter()
        .filter(|field| field.kind == SettingKind::Secret)
        .filter_map(|field| resolved.0.get(&field.key).and_then(Value::as_str))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{EventKind, Message, Severity};
    use crate::render::render;
    use crate::testing::push_descriptor;
    use serde_json::json;

    /// A descriptor with every setting kind, body format and capability populated. The
    /// first-party descriptors' own round trip runs in `hotsheet-notifiers`' conformance
    /// over both transports (HS2-PT5ZYX).
    fn sample() -> NotifierDescriptor {
        NotifierDescriptor {
            id: "sample".into(),
            display_name: "Sample".into(),
            description: "Every field populated.".into(),
            capabilities: Capabilities {
                formats: vec![BodyFormat::Markdown, BodyFormat::Html, BodyFormat::Plain],
                max_title_bytes: 120,
                max_body_bytes: 2000,
                attachments: AttachmentLimits {
                    max_count: 3,
                    max_bytes: 1000,
                    max_total_bytes: 2500,
                    images_only: true,
                },
                priority: true,
                click_url: true,
                audio: true,
            },
            settings: vec![
                SettingField::new("url", "URL", SettingKind::Secret)
                    .required()
                    .help("Where to send."),
                SettingField::new(
                    "method",
                    "Method",
                    SettingKind::Choice {
                        choices: vec!["POST".into(), "PUT".into()],
                    },
                )
                .default_value(json!("POST")),
                SettingField::new("signing_secret", "Signing Secret", SettingKind::Secret),
                SettingField::new("label", "Label", SettingKind::String),
                SettingField::new("recipients", "Recipients", SettingKind::List),
                SettingField::new("timeout_seconds", "Timeout", SettingKind::Number)
                    .default_value(json!(10)),
                SettingField::new("markdown", "Markdown", SettingKind::Bool)
                    .default_value(json!(true)),
            ],
            source: NotifierSource::BuiltIn,
        }
    }

    /// HS2-MSZSQ8: descriptors survive the contract unchanged.
    #[test]
    fn hs2_mszsq8_descriptors_round_trip() {
        for original in [sample(), push_descriptor()] {
            let back = descriptor(&description(&original), NotifierSource::BuiltIn).unwrap();
            assert_eq!(back, original, "{}", original.id);
        }
    }

    /// HS2-MSZSQ8: a fully populated rendered message survives the contract unchanged.
    #[test]
    fn hs2_mszsq8_rendered_message_round_trips() {
        let mut message = Message::new(EventKind::TicketStatusChanged, "Shipped");
        message.body = "**Done** <b>now</b>".into();
        message.severity = Severity::Warning;
        message.project = Some("checkout-abc123".into());
        message.project_name = Some("Synthetic".into());
        message.url = Some("https://example.invalid/t/1".into());
        message.ticket = Some(TicketFacts {
            slug: "HS2-AAAAAA".into(),
            title: Some("Title".into()),
            status: Some("completed".into()),
            previous_status: Some("started".into()),
            category: Some("bug".into()),
            priority: Some("high".into()),
            tags: vec!["a".into(), "b".into()],
            views: vec![ViewRef {
                checkout: "checkout-abc123".into(),
                view: "v1".into(),
            }],
        });
        message.attachments = vec![Attachment {
            name: "a.png".into(),
            content_type: "image/png".into(),
            bytes: vec![0, 1, 2, 255],
        }];
        for notifier in [sample(), push_descriptor()] {
            let original = render(&message, &notifier.capabilities);
            assert_eq!(rendered(&super::message(&original)).unwrap(), original);
        }
    }

    #[test]
    fn hs2_mszsq8_settings_round_trip_and_name_only_keys_in_errors() {
        let mut original = Resolved::default();
        original
            .0
            .insert("url".into(), json!("https://hooks.invalid/x"));
        original.0.insert("tags".into(), json!(["a", "b"]));
        original.0.insert("priority".into(), json!(4.5));
        original.0.insert("markdown".into(), json!(true));
        assert_eq!(resolved(&settings(&original)).unwrap(), original);
        let bad: HashMap<_, _> = [("url".to_string(), "s3cr3t-not-json".to_string())].into();
        let error = resolved(&bad).unwrap_err();
        assert!(
            error.contains("url") && !error.contains("s3cr3t"),
            "{error}"
        );
    }

    #[test]
    fn hs2_mszsq8_secret_values_come_only_from_secret_fields() {
        let fields = sample().settings;
        let mut resolved = Resolved::default();
        resolved
            .0
            .insert("url".into(), json!("https://hooks.invalid/x"));
        resolved.0.insert("method".into(), json!("POST"));
        resolved.0.insert("signing_secret".into(), json!("sign-me"));
        let mut values = secret_values(&fields, &resolved);
        values.sort_unstable();
        assert_eq!(values, ["https://hooks.invalid/x", "sign-me"]);
    }

    #[test]
    fn malformed_descriptions_are_refused() {
        let mut bad = description(&sample());
        bad.id = "Bad Id".into();
        assert!(descriptor(&bad, NotifierSource::BuiltIn).is_err());
        let mut bad = description(&sample());
        bad.capabilities = None;
        assert!(descriptor(&bad, NotifierSource::BuiltIn).is_err());
        let mut bad = description(&sample());
        bad.settings[0].kind = "blob".into();
        assert!(descriptor(&bad, NotifierSource::BuiltIn).is_err());
        let mut bad = description(&sample());
        bad.capabilities.as_mut().unwrap().formats = vec!["rtf".into()];
        assert!(descriptor(&bad, NotifierSource::BuiltIn).is_err());
        let mut message = message(&render(
            &Message::new(EventKind::Test, "x"),
            &sample().capabilities,
        ));
        message.event = "ticket.unknown".into();
        assert!(rendered(&message).is_err());
    }
}
