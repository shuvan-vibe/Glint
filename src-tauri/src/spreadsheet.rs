use crate::error::ViewerError;
use crate::fs_readonly::open_readonly;
use calamine::{open_workbook_auto_from_rs, Data, Range, Reader};
use serde::Serialize;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

const MAX_SPREADSHEET_BYTES: u64 = 150 * 1024 * 1024; // 150 MB

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpreadsheetOpenResult {
    pub doc_id: u64,
    pub file_size: u64,
    pub sheet_names: Vec<String>,
    pub active_sheet_index: usize,
    pub headers: Vec<String>,
    pub total_rows: usize,
    pub col_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetRowsResponse {
    pub sheet_index: usize,
    pub start_row: usize,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub col_count: usize,
}

#[derive(Debug)]
pub struct SpreadsheetState {
    pub doc_id: u64,
    pub path: PathBuf,
    pub sheet_names: Vec<String>,
    pub active_sheet_index: usize,
    pub active_range: Range<Data>,
}

/// Converts 0-based column index to Excel column letters (0 -> "A", 25 -> "Z", 26 -> "AA").
pub fn excel_col_name(mut col: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.reverse();
    chars.into_iter().collect()
}

fn format_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{:.0}", f)
            } else {
                // Trim noisy floating point precision while preserving exact readable numbers
                let s = format!("{}", f);
                s
            }
        }
        Data::Bool(b) => {
            if *b {
                "TRUE".to_string()
            } else {
                "FALSE".to_string()
            }
        }
        Data::DateTime(dt) => {
            if let Some(naive) = dt.as_datetime() {
                if naive.time().to_string() == "00:00:00" {
                    naive.date().to_string()
                } else {
                    naive.to_string()
                }
            } else {
                dt.to_string()
            }
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#ERR({})", e),
    }
}

fn load_sheet_range(path: &Path, sheet_name: &str) -> Result<Range<Data>, ViewerError> {
    let mut file = open_readonly(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| ViewerError::from_io(path, &e))?;
    let mut wb = open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| {
        ViewerError::corrupt(
            path,
            format!("Unable to open spreadsheet workbook: {}", e),
        )
    })?;

    wb.worksheet_range(sheet_name).map_err(|e| {
        ViewerError::corrupt(
            path,
            format!("Unable to read worksheet '{}': {}", sheet_name, e),
        )
    })
}

pub fn open_spreadsheet(
    path: &Path,
    doc_id: u64,
) -> Result<(SpreadsheetState, SpreadsheetOpenResult), ViewerError> {
    let mut file = open_readonly(path)?;
    let file_size = file
        .metadata()
        .map_err(|e| ViewerError::from_io(path, &e))?
        .len();

    if file_size > MAX_SPREADSHEET_BYTES {
        return Err(ViewerError::too_large(
            path,
            MAX_SPREADSHEET_BYTES / (1024 * 1024),
            "Spreadsheet workbooks over 150 MB exceed the safe in-memory parsing limit.",
        ));
    }

    let mut bytes = Vec::with_capacity(file_size as usize);
    file.read_to_end(&mut bytes)
        .map_err(|e| ViewerError::from_io(path, &e))?;

    let mut wb = open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| {
        ViewerError::corrupt(
            path,
            format!("Could not parse workbook (XLSX/XLS/XLSM/ODS): {}", e),
        )
    })?;

    let sheet_names = wb.sheet_names().to_vec();
    if sheet_names.is_empty() {
        return Err(ViewerError::corrupt(
            path,
            "This workbook contains no readable worksheets.",
        ));
    }

    let active_range = wb.worksheet_range(&sheet_names[0]).map_err(|e| {
        ViewerError::corrupt(
            path,
            format!("Could not read first sheet '{}': {}", sheet_names[0], e),
        )
    })?;

    let (total_rows, col_count) = active_range.get_size();
    let headers = (0..col_count).map(excel_col_name).collect();

    let state = SpreadsheetState {
        doc_id,
        path: path.to_path_buf(),
        sheet_names: sheet_names.clone(),
        active_sheet_index: 0,
        active_range,
    };

    let result = SpreadsheetOpenResult {
        doc_id,
        file_size,
        sheet_names,
        active_sheet_index: 0,
        headers,
        total_rows,
        col_count,
    };

    Ok((state, result))
}

impl SpreadsheetState {
    pub fn select_sheet(&mut self, sheet_index: usize) -> Result<SpreadsheetOpenResult, ViewerError> {
        if sheet_index >= self.sheet_names.len() {
            return Err(ViewerError::custom(
                "io_error",
                "Invalid sheet",
                "Requested sheet index is out of bounds.",
            ));
        }

        if sheet_index != self.active_sheet_index {
            let name = self.sheet_names[sheet_index].clone();
            let range = load_sheet_range(&self.path, &name)?;
            self.active_range = range;
            self.active_sheet_index = sheet_index;
        }

        let file_size = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        let (total_rows, col_count) = self.active_range.get_size();
        let headers = (0..col_count).map(excel_col_name).collect();

        Ok(SpreadsheetOpenResult {
            doc_id: self.doc_id,
            file_size,
            sheet_names: self.sheet_names.clone(),
            active_sheet_index: self.active_sheet_index,
            headers,
            total_rows,
            col_count,
        })
    }

    pub fn read_row_range(&self, start_row: usize, count: usize) -> SheetRowsResponse {
        let (total_rows, col_count) = self.active_range.get_size();
        if total_rows == 0 || start_row >= total_rows || count == 0 {
            return SheetRowsResponse {
                sheet_index: self.active_sheet_index,
                start_row,
                rows: Vec::new(),
                total_rows,
                col_count,
            };
        }

        let end_row = (start_row + count).min(total_rows);
        let mut rows = Vec::with_capacity(end_row - start_row);

        for r in start_row..end_row {
            let mut row_vals = Vec::with_capacity(col_count);
            for c in 0..col_count {
                if let Some(cell) = self.active_range.get((r, c)) {
                    row_vals.push(format_cell(cell));
                } else {
                    row_vals.push(String::new());
                }
            }
            rows.push(row_vals);
        }

        SheetRowsResponse {
            sheet_index: self.active_sheet_index,
            start_row,
            rows,
            total_rows,
            col_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_excel_column_names() {
        assert_eq!(excel_col_name(0), "A");
        assert_eq!(excel_col_name(25), "Z");
        assert_eq!(excel_col_name(26), "AA");
        assert_eq!(excel_col_name(27), "AB");
        assert_eq!(excel_col_name(701), "ZZ");
        assert_eq!(excel_col_name(702), "AAA");
    }

    #[test]
    fn rejects_corrupt_xlsx() {
        let dir = std::env::temp_dir().join(format!("glint_test_xls_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("broken.xlsx");
        std::fs::write(&p, b"not a valid zip or workbook").unwrap();

        let err = open_spreadsheet(&p, 1).expect_err("should fail cleanly");
        assert_eq!(err.kind, "corrupt");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
