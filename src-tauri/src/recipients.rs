use calamine::{open_workbook_auto, Data, Range, Reader};
use lettre::message::Mailbox;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BatchType {
    Interview,
    Admission,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipient {
    pub row: usize,
    pub name: String,
    pub email: String,
    pub department: Option<String>,
    pub qq_group_id: Option<String>,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Interview,
    Admitted,
    Rejected,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub recipients: Vec<Recipient>,
    pub skipped_rows: Vec<usize>,
    pub issues: Vec<RecipientIssue>,
}

#[derive(Debug, Serialize)]
pub struct RecipientIssue {
    pub rows: Vec<usize>,
    pub reason: &'static str,
}

fn supplied(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), None | Some("" | "无"))
}

// Use the exact address that lettre would deliver to. Display names, case and
// surrounding spaces must not hide a second notification to the same inbox.
pub fn validate_recipients(recipients: &[Recipient]) -> Result<Vec<Mailbox>, Vec<RecipientIssue>> {
    let mut addresses = Vec::with_capacity(recipients.len());
    let mut groups: HashMap<String, Vec<&Recipient>> = HashMap::new();
    let mut issues = Vec::new();
    for recipient in recipients {
        let mut flag = |reason| {
            issues.push(RecipientIssue {
                rows: vec![recipient.row],
                reason,
            });
        };
        if recipient.name.trim().is_empty() {
            flag("缺少姓名");
        }
        let has_department = supplied(recipient.department.as_deref());
        match recipient.outcome {
            Outcome::Admitted => {
                if !has_department {
                    flag("录取通知缺少录取部门");
                }
                if !supplied(recipient.qq_group_id.as_deref()) {
                    flag("录取通知缺少群号");
                }
            }
            Outcome::Rejected if has_department => flag("未录取通知与录取部门冲突"),
            _ => {}
        }
        match recipient.email.trim().parse::<Mailbox>() {
            Ok(mailbox) => {
                groups
                    .entry(mailbox.email.to_string().to_lowercase())
                    .or_default()
                    .push(recipient);
                addresses.push(mailbox);
            }
            Err(_) => flag("邮箱格式错误"),
        }
    }
    for group in groups.into_values().filter(|group| group.len() > 1) {
        let first = group[0];
        let conflict = group.iter().skip(1).any(|other| {
            other.outcome != first.outcome
                || (first.outcome == Outcome::Admitted
                    && (other.department != first.department
                        || other.qq_group_id != first.qq_group_id))
        });
        issues.push(RecipientIssue {
            rows: group.iter().map(|recipient| recipient.row).collect(),
            reason: if conflict {
                "同一邮箱的通知内容冲突"
            } else {
                "邮箱重复"
            },
        });
    }
    if issues.is_empty() {
        Ok(addresses)
    } else {
        issues.sort_by_key(|issue| issue.rows[0]);
        Err(issues)
    }
}

fn text(cell: Option<&Data>) -> String {
    match cell {
        Some(Data::String(value)) => value.trim().to_owned(),
        Some(Data::Float(value)) if value.fract() == 0.0 => format!("{value:.0}"),
        Some(Data::Float(value)) => value.to_string(),
        Some(Data::Int(value)) => value.to_string(),
        Some(Data::Bool(value)) => value.to_string(),
        Some(value) => value.to_string().trim().to_owned(),
        None => String::new(),
    }
}

pub fn read_workbook(path: &str, batch_type: BatchType) -> Result<ImportResult, String> {
    let mut workbook =
        open_workbook_auto(path).map_err(|error| format!("无法打开 Excel：{error}"))?;
    let range = workbook
        .worksheet_range_at(0)
        .ok_or_else(|| "Excel 中没有工作表".to_string())?
        .map_err(|error| format!("无法读取工作表：{error}"))?;
    read_sheet(&range, batch_type)
}

fn read_sheet(range: &Range<Data>, batch_type: BatchType) -> Result<ImportResult, String> {
    // Calamine's range can start below row 1 when a sheet has blank leading rows.
    let first_row = range.start().map_or(0, |(row, _)| row as usize);
    let mut rows = range.rows();
    let headers = rows.next().ok_or_else(|| "Excel 是空表".to_string())?;
    let required: &[&str] = match batch_type {
        BatchType::Interview => &["姓名", "邮箱"],
        BatchType::Admission => &["姓名", "邮箱", "录取部门", "群号"],
    };
    let mut columns = HashMap::new();
    for (index, cell) in headers.iter().enumerate() {
        let header = text(Some(cell));
        if columns.insert(header.clone(), index).is_some() && required.contains(&header.as_str()) {
            return Err(format!("Excel 包含重复的“{header}”列"));
        }
    }
    for &header in required {
        if !columns.contains_key(header) {
            return Err(format!("Excel 缺少“{header}”列"));
        }
    }

    let mut recipients = Vec::new();
    let mut skipped_rows = Vec::new();
    for (offset, row) in rows.enumerate() {
        let row_number = first_row + offset + 2;
        let get = |name: &str| text(columns.get(name).and_then(|index| row.get(*index)));
        let name = get("姓名");
        let email = get("邮箱");
        if email.is_empty() {
            if !name.is_empty() || row.iter().any(|cell| !text(Some(cell)).is_empty()) {
                skipped_rows.push(row_number);
            }
            continue;
        }
        for &header in required {
            if matches!(row.get(columns[header]), Some(Data::Error(_))) {
                return Err(format!(
                    "第 {row_number} 行“{header}”包含 Excel 错误，请核对后重新导入"
                ));
            }
        }
        let department = get("录取部门");
        let qq_group_id = get("群号");
        let outcome = match batch_type {
            BatchType::Interview => Outcome::Interview,
            BatchType::Admission if supplied(Some(&department)) => Outcome::Admitted,
            BatchType::Admission => Outcome::Rejected,
        };
        recipients.push(Recipient {
            row: row_number,
            name,
            email,
            department: (!department.is_empty()).then_some(department),
            qq_group_id: (!qq_group_id.is_empty()).then_some(qq_group_id),
            outcome,
        });
    }
    if recipients.is_empty() {
        return Err("名单中没有包含邮箱的有效收件人".into());
    }
    let issues = validate_recipients(&recipients).err().unwrap_or_default();
    Ok(ImportResult {
        recipients,
        skipped_rows,
        issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_cells_keep_readable_values() {
        assert_eq!(text(Some(&Data::Float(12345.0))), "12345");
        assert_eq!(text(Some(&Data::Int(678))), "678");
    }

    #[test]
    fn import_preserves_preview_and_reports_actual_sheet_rows() {
        let mut sheet = Range::new((3, 1), (7, 2));
        for (row, name, address) in [
            (3, "姓名", "邮箱"),
            (4, "甲", "test@example.com"),
            (5, "乙", ""),
            (6, "丙", "invalid"),
            (7, "丁", "TEST@example.com"),
        ] {
            sheet.set_value((row, 1), Data::String(name.into()));
            sheet.set_value((row, 2), Data::String(address.into()));
        }
        let result = read_sheet(&sheet, BatchType::Interview).unwrap();
        assert_eq!(result.skipped_rows, [6]);
        assert_eq!(result.recipients.len(), 3);
        assert_eq!(result.issues.len(), 2);
        assert_eq!(result.issues[0].rows, [5, 8]);
        assert_eq!(result.issues[1].rows, [7]);
    }

    fn sheet(rows: &[&[&str]]) -> Range<Data> {
        let mut sheet = Range::new((0, 0), (rows.len() as u32 - 1, rows[0].len() as u32 - 1));
        for (row, values) in rows.iter().enumerate() {
            for (col, value) in values.iter().enumerate() {
                sheet.set_value((row as u32, col as u32), Data::String((*value).into()));
            }
        }
        sheet
    }

    #[test]
    fn empty_workbooks_report_a_clear_error_without_reading_user_data() {
        let sample = sheet(&[&["姓名", "邮箱", "录取部门", "群号"]]);
        for batch in [BatchType::Interview, BatchType::Admission] {
            assert_eq!(
                read_sheet(&sample, batch).unwrap_err(),
                "名单中没有包含邮箱的有效收件人"
            );
        }
    }

    #[test]
    fn ambiguous_columns_and_broken_results_do_not_choose_an_address_or_outcome() {
        let duplicate = sheet(&[
            &["姓名", "邮箱", " 邮箱 "],
            &["甲", "one@example.com", "other@example.com"],
        ]);
        assert!(read_sheet(&duplicate, BatchType::Interview)
            .unwrap_err()
            .contains("重复的“邮箱”列"));
        let mut broken = sheet(&[
            &["姓名", "邮箱", "录取部门", "群号"],
            &["甲", "a@example.com", "", "12345"],
        ]);
        broken.set_value((1, 2), Data::Error(calamine::CellErrorType::NA));
        assert!(read_sheet(&broken, BatchType::Admission)
            .unwrap_err()
            .contains("第 2 行“录取部门”"));
        assert!(read_sheet(&broken, BatchType::Interview).is_ok());
    }

    #[test]
    fn required_values_follow_the_actual_template_at_import_and_preflight() {
        let sample = sheet(&[
            &["姓名", "邮箱", "录取部门", "群号"],
            &["甲", "a@example.com", "技术部", "   "],
            &["  ", "B <A@example.com>", "无", ""],
            &["乙", "b@example.com", "", ""],
            &["丙", "c@example.com", "无", ""],
            &["丁", "", "技术部", ""],
            &["戊", "d@example.com", "技术部", "000112"],
        ]);
        let admission = read_sheet(&sample, BatchType::Admission).unwrap();
        assert_eq!(admission.skipped_rows, [6]);
        let expected = vec![
            (vec![2], "录取通知缺少群号"),
            (vec![2, 3], "同一邮箱的通知内容冲突"),
            (vec![3], "缺少姓名"),
        ];
        for issues in [
            admission.issues,
            validate_recipients(&admission.recipients).unwrap_err(),
        ] {
            let reasons: Vec<_> = issues.into_iter().map(|i| (i.rows, i.reason)).collect();
            assert_eq!(reasons, expected);
        }
        let interview = read_sheet(&sample, BatchType::Interview).unwrap();
        assert_eq!(interview.issues.len(), 2);
        assert_eq!(interview.issues[0].reason, "邮箱重复");
        assert_eq!(interview.issues[1].reason, "缺少姓名");
    }
}
