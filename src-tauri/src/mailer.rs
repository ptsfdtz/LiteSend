use crate::{
    recipients::{validate_recipients, Outcome, Recipient},
    settings::MailSettings,
};
use lettre::{
    message::{header::ContentType, Mailbox},
    transport::smtp::authentication::Credentials,
    Message, SmtpTransport, Transport,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

const INTERVIEW_TEMPLATE: &str = include_str!("../../web/面试通知.html");
const ADMITTED_TEMPLATE: &str = include_str!("../../web/录取通知.html");
const REJECTED_TEMPLATE: &str = include_str!("../../web/未录取通知.html");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendRequest {
    pub recipients: Vec<Recipient>,
    pub settings: MailSettings,
    pub password: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendSummary {
    pub total: usize,
    pub sent: usize,
    pub failed: usize,
    // The final command result is authoritative even when a progress event is lost.
    pub failed_rows: Vec<usize>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SendProgress {
    index: usize,
    total: usize,
    name: String,
    email: String,
    success: bool,
    error: Option<String>,
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
        // Spreadsheet text must stay literal during subsequent template passes.
        .replace('{', "&#123;")
        .replace('}', "&#125;")
}

pub fn render_recipient(recipient: &Recipient) -> Result<String, String> {
    let template = match recipient.outcome {
        Outcome::Interview => INTERVIEW_TEMPLATE,
        Outcome::Admitted => ADMITTED_TEMPLATE,
        Outcome::Rejected => REJECTED_TEMPLATE,
    };
    let html = template
        .replace("{{name}}", &escape_html(&recipient.name))
        .replace(
            "{{department}}",
            &escape_html(recipient.department.as_deref().unwrap_or("")),
        )
        .replace(
            "{{qqGroupId}}",
            &escape_html(recipient.qq_group_id.as_deref().unwrap_or("")),
        );
    Ok(html)
}

fn label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Interview => "面试",
        Outcome::Admitted => "录取",
        Outcome::Rejected => "未录取",
    }
}

fn build_message(from: Mailbox, to: Mailbox, recipient: &Recipient) -> Result<Message, String> {
    Message::builder()
        .from(from)
        .to(to)
        .subject(format!(
            "南京工业大学大学生科学技术协会{}通知",
            label(recipient.outcome)
        ))
        .header(ContentType::TEXT_HTML)
        .body(render_recipient(recipient)?)
        .map_err(|error| format!("无法生成邮件：{error}"))
}

pub fn send_all(app: &AppHandle, request: SendRequest) -> Result<SendSummary, String> {
    send_batch(
        request,
        |settings, password| {
            let credentials = Credentials::new(settings.username.clone(), password);
            Ok(SmtpTransport::relay(&settings.smtp_host)
                .map_err(|error| format!("SMTP 服务器配置错误：{error}"))?
                .port(settings.smtp_port)
                .credentials(credentials)
                .build())
        },
        |progress| {
            let _ = app.emit("send-progress", progress);
        },
    )
}

fn send_batch<T: Transport>(
    request: SendRequest,
    connect: impl FnOnce(&MailSettings, String) -> Result<T, String>,
    mut report: impl FnMut(SendProgress),
) -> Result<SendSummary, String>
where
    T::Error: std::fmt::Display,
{
    if request.recipients.is_empty() {
        return Err("收件名单为空".into());
    }
    if request.settings.smtp_host.trim().is_empty()
        || request.settings.username.trim().is_empty()
        || request.password.is_empty()
    {
        return Err("发件设置不完整".into());
    }
    // Recheck the actual request before creating a transport, even if the
    // workbook passed import validation. Stream the HTML one message at a time.
    let from: Mailbox = request
        .settings
        .username
        .trim()
        .parse()
        .map_err(|_| "发件邮箱格式不正确".to_string())?;
    let addresses = validate_recipients(&request.recipients).map_err(|issues| {
        let details = issues
            .iter()
            .map(|issue| {
                let rows = issue
                    .rows
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join("、");
                format!("第 {rows} 行{}", issue.reason)
            })
            .collect::<Vec<_>>()
            .join("；");
        format!("未发送任何邮件。请修改 Excel 后重新导入。{details}")
    })?;
    let transport = connect(&request.settings, request.password)?;
    let total = request.recipients.len();
    let mut failed_rows = Vec::new();
    for (offset, (recipient, to)) in request.recipients.iter().zip(addresses).enumerate() {
        let result = build_message(from.clone(), to, recipient).and_then(|message| {
            transport
                .send(&message)
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
        let success = result.is_ok();
        if !success {
            failed_rows.push(recipient.row);
        }
        report(SendProgress {
            index: offset + 1,
            total,
            name: recipient.name.clone(),
            email: recipient.email.clone(),
            success,
            error: result.err(),
        });
    }
    Ok(SendSummary {
        total,
        sent: total - failed_rows.len(),
        failed: failed_rows.len(),
        failed_rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lettre::transport::stub::StubTransport;

    fn request(entries: &[(usize, &str, Outcome)]) -> SendRequest {
        SendRequest {
            settings: MailSettings {
                smtp_host: "smtp.invalid".into(),
                smtp_port: 465,
                username: "sender@example.com".into(),
            },
            password: "test-only".into(),
            recipients: entries
                .iter()
                .map(|&(row, email, outcome)| Recipient {
                    row,
                    name: format!("样例{row}"),
                    email: email.into(),
                    outcome,
                    department: (outcome == Outcome::Admitted).then(|| "一部".into()),
                    qq_group_id: (outcome == Outcome::Admitted).then(|| "1234".into()),
                })
                .collect(),
        }
    }

    fn blocked(request: SendRequest) -> String {
        send_batch::<StubTransport>(
            request,
            |_, _| panic!("must validate before opening a transport"),
            |_| panic!("must not report any deliveries"),
        )
        .unwrap_err()
    }

    #[test]
    fn all_address_errors_are_reported_before_the_first_delivery() {
        let error = blocked(request(&[
            (2, "valid@example.com", Outcome::Interview),
            (3, "not-an-email", Outcome::Interview),
            (5, "a@example.com, b@example.com", Outcome::Interview),
            (6, "   ", Outcome::Interview),
        ]));
        for row in [3, 5, 6] {
            assert!(error.contains(&format!("第 {row} 行邮箱格式错误")));
        }
        assert!(!error.contains("example.com"));
    }

    #[test]
    fn display_names_and_case_cannot_hide_duplicate_or_conflicting_notices() {
        let error = blocked(request(&[
            (2, "A <A@example.com>", Outcome::Admitted),
            (3, "b@example.com", Outcome::Rejected),
            (5, " a@EXAMPLE.com ", Outcome::Rejected),
            (6, "b@example.com", Outcome::Rejected),
            (8, "a@example.com", Outcome::Admitted),
        ]));
        assert!(error.contains("第 2、5、8 行同一邮箱的通知内容冲突"));
        assert!(error.contains("第 3、6 行邮箱重复"));
    }

    #[test]
    fn conflicting_admission_details_are_flagged() {
        let mut batch = request(&[
            (4, "a@example.com", Outcome::Admitted),
            (9, "a@example.com", Outcome::Admitted),
        ]);
        batch.recipients[0].department = Some("一部".into());
        batch.recipients[1].department = Some("二部".into());
        assert!(blocked(batch).contains("第 4、9 行同一邮箱的通知内容冲突"));
    }

    #[test]
    fn invalid_template_fields_stop_the_whole_request_before_transport() {
        let mut batch = request(&[
            (2, "a@example.com", Outcome::Interview),
            (5, "b@example.com", Outcome::Interview),
            (6, "c@example.com", Outcome::Admitted),
            (7, "d@example.com", Outcome::Admitted),
            (8, "e@example.com", Outcome::Rejected),
        ]);
        batch.recipients[1].name = "  ".into();
        batch.recipients[2].department = Some("无".into());
        batch.recipients[3].department = Some("一部".into());
        batch.recipients[3].qq_group_id = Some("  ".into());
        batch.recipients[4].department = Some("一部".into());
        let error = blocked(batch);
        assert!(error.contains("第 5 行缺少姓名"));
        assert!(error.contains("第 6 行录取通知缺少录取部门"));
        assert!(error.contains("第 7 行录取通知缺少群号"));
        assert!(error.contains("第 8 行未录取通知与录取部门冲突"));
    }

    #[test]
    fn invalid_sender_never_opens_transport() {
        let mut batch = request(&[(2, "reader@example.com", Outcome::Interview)]);
        batch.settings.username = "invalid".into();
        assert_eq!(blocked(batch), "发件邮箱格式不正确");
    }

    #[test]
    fn valid_rows_keep_their_order_and_transport_progress() {
        for (stub, sent) in [
            (StubTransport::new_ok(), 2),
            (StubTransport::new_error(), 0),
        ] {
            let batch = request(&[
                (2, "a@example.com", Outcome::Admitted),
                (4, "a+tag@example.com", Outcome::Rejected),
            ]);
            let mut progress = Vec::new();
            let summary =
                send_batch(batch, |_, _| Ok(stub.clone()), |event| progress.push(event)).unwrap();
            assert_eq!(
                (summary.total, summary.sent, summary.failed),
                (2, sent, 2 - sent)
            );
            assert_eq!(
                summary.failed_rows,
                if sent == 2 { vec![] } else { vec![2, 4] }
            );
            let messages = stub.messages();
            assert_eq!(messages.len(), 2);
            assert_eq!(progress.len(), 2);
            for (i, email) in ["a@example.com", "a+tag@example.com"].iter().enumerate() {
                assert_eq!(messages[i].0.to()[0].to_string(), *email);
                assert_eq!(progress[i].email, *email);
                assert_eq!(progress[i].index, i + 1);
                assert_eq!(progress[i].success, sent == 2);
            }
        }
    }

    #[test]
    fn mixed_deliveries_return_the_failed_excel_rows_even_without_progress() {
        struct LocalTransport;
        impl Transport for LocalTransport {
            type Ok = ();
            type Error = &'static str;

            fn send_raw(
                &self,
                envelope: &lettre::address::Envelope,
                _: &[u8],
            ) -> Result<(), Self::Error> {
                if envelope.to()[0].to_string() == "b@example.com" {
                    Err("synthetic failure")
                } else {
                    Ok(())
                }
            }
        }

        let batch = request(&[
            (2, "a@example.com", Outcome::Interview),
            (7, "B <b@example.com>", Outcome::Interview),
            (9, "c@example.com", Outcome::Interview),
        ]);
        let summary = send_batch(batch, |_, _| Ok(LocalTransport), |_| {}).unwrap();
        assert_eq!(
            serde_json::to_value(summary).unwrap(),
            serde_json::json!({"total": 3, "sent": 2, "failed": 1, "failedRows": [7]})
        );
    }

    #[test]
    fn preview_does_not_expand_template_tokens_inside_spreadsheet_values() {
        let mut batch = request(&[(2, "sample@example.com", Outcome::Admitted)]);
        let recipient = &mut batch.recipients[0];
        recipient.name = "{{department}}".into();
        recipient.department = Some("一部{{qqGroupId}}".into());
        let html = render_recipient(recipient).unwrap();
        assert!(html.contains("&#123;&#123;department&#125;&#125;"));
        assert!(html.contains("一部&#123;&#123;qqGroupId&#125;&#125;"));
        assert!(!html.contains("一部1234"));
    }

    #[test]
    fn preview_escapes_spreadsheet_values() {
        let recipient = Recipient {
            row: 2,
            name: "<小明>".into(),
            email: "x@example.com".into(),
            department: Some("技术&部".into()),
            qq_group_id: Some("123".into()),
            outcome: Outcome::Admitted,
        };
        let html = render_recipient(&recipient).unwrap();
        assert!(html.contains("&lt;小明&gt;"));
        assert!(html.contains("技术&amp;部"));
        assert!(!html.contains("{{qqGroupId}}"));
    }
}
