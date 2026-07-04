//! The `read` tool implementation. Reads file contents (with line-range
//! slicing and large-file truncation) or lists a directory. The schema and
//! wiring live with the `#[tool] read` method in `lib.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::format::{
    clamp_excerpt_chars, LARGE_FILE_HEAD, LARGE_FILE_TAIL, MAX_FILE_PREVIEW_LINES,
};
use crate::response::{ReadData, ToolResponse};
use crate::state::{err_summary, Inner, ReadOutput};

pub(crate) async fn run_read(
    inner: &Arc<Inner>,
    path: String,
    start_line: Option<i64>,
    end_line: Option<i64>,
) -> ToolResponse<ReadData> {
    let p = Path::new(&path);
    let result = match inner.read(p).await {
        Ok(r) => r,
        Err(e) => return ToolResponse::error(err_summary(&e), e.to_string()),
    };
    match result {
        ReadOutput::Dir(mut entries) => {
            let total = entries.len();
            entries.truncate(200);
            let excerpt = entries.join("\n");
            ToolResponse::ok(
                format!("DIR {path} ({total} entries)"),
                ReadData {
                    path,
                    lines: total,
                    bytes: excerpt.len(),
                    // A directory listing has no file content to hash.
                    sha256: String::new(),
                    excerpt,
                    excerpt_range: (1, total.min(200)),
                },
            )
        }
        ReadOutput::File(bytes) => format_file(path, bytes, start_line, end_line),
    }
}

fn format_file(
    path: String,
    bytes: Vec<u8>,
    start_line: Option<i64>,
    end_line: Option<i64>,
) -> ToolResponse<ReadData> {
    let size = bytes.len();
    // Hash the full file content once, before `bytes` is sliced/decoded below,
    // so every branch can report a stable identity for what was read.
    let sha256 = crate::format::sha256_hex(&bytes);
    if size > 1_000_000 && start_line.is_none() && end_line.is_none() {
        return ToolResponse::truncated(
            format!("large file ({size} bytes); pass start_line/end_line"),
            ReadData {
                path,
                lines: 0,
                bytes: size,
                sha256,
                excerpt: String::new(),
                excerpt_range: (0, 0),
            },
        );
    }
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => return ToolResponse::error("utf-8 decode", e.to_string()),
    };
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if start_line.is_none() && end_line.is_none() && total > MAX_FILE_PREVIEW_LINES {
        let head = &lines[..LARGE_FILE_HEAD];
        let tail = &lines[total.saturating_sub(LARGE_FILE_TAIL)..];
        let head_str: String = head
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{:4}: {l}", i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let tail_str: String = tail
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{:4}: {l}", total - LARGE_FILE_TAIL + i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let elided = total - LARGE_FILE_HEAD - LARGE_FILE_TAIL;
        let excerpt = clamp_excerpt_chars(&format!(
            "--- first {LARGE_FILE_HEAD} lines ---\n{head_str}\n--- ({elided} lines elided) ---\n--- last {LARGE_FILE_TAIL} lines ---\n{tail_str}"
        ));
        return ToolResponse::truncated(
            format!("FILE {path} ({total} lines, {size} bytes)"),
            ReadData {
                path,
                lines: total,
                bytes: size,
                sha256,
                excerpt,
                excerpt_range: (1, total),
            },
        );
    }
    let s = start_line.map_or(1, |n| (n.max(1) as usize).min(total));
    let e = end_line.map_or(total, |n| (n.max(1) as usize).min(total));
    // An inverted request (`start_line > end_line`) or a start past EOF would
    // panic a bare slice. Clamp so `lo <= hi <= total` and use `get`, which
    // yields an empty view instead of blowing up the read tool (M11).
    let lo = s.saturating_sub(1).min(total);
    let hi = e.min(total).max(lo);
    let sliced = lines.get(lo..hi).unwrap_or(&[]);
    let body = clamp_excerpt_chars(
        &sliced
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{:4}: {l}", s + i))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    ToolResponse::ok(
        format!("FILE {path} (lines {s}-{e} of {total})"),
        ReadData {
            path,
            lines: total,
            bytes: size,
            sha256,
            excerpt: body,
            excerpt_range: (s, e),
        },
    )
}
