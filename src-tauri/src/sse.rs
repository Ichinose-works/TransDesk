//! 把流式响应的字节切成一个个事件。云端几家和兼容接口用 SSE，Ollama 自己的接口是一行一个 JSON。

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// 网络上一块一块到的字节可能把一个事件、甚至一个汉字切成两半，
/// 所以先按字节攒着，凑齐一个事件（遇到空行）再解码。
#[derive(Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    lines: bool,
}

impl SseParser {
    /// 一行就是一个事件，没有 data: 这样的前缀。
    pub fn lines() -> Self {
        Self { buffer: Vec::new(), lines: true }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some((end, separator)) = self.boundary() {
            let block: Vec<u8> = self.buffer.drain(..end + separator).take(end).collect();
            if let Some(event) = self.parse(&block) {
                events.push(event);
            }
        }
        events
    }

    /// 流结束时，最后一个事件后面可能没有空行。
    pub fn finish(&mut self) -> Option<SseEvent> {
        let block = std::mem::take(&mut self.buffer);
        self.parse(&block)
    }

    fn boundary(&self) -> Option<(usize, usize)> {
        if self.lines {
            return self.buffer.iter().position(|byte| *byte == b'\n').map(|end| (end, 1));
        }
        find_boundary(&self.buffer)
    }

    fn parse(&self, block: &[u8]) -> Option<SseEvent> {
        if self.lines {
            let data = String::from_utf8_lossy(block).trim().to_owned();
            return (!data.is_empty()).then_some(SseEvent { event: None, data });
        }
        parse_block(block)
    }
}

/// 找到第一个空行，返回事件内容的长度和分隔符的长度。
fn find_boundary(buffer: &[u8]) -> Option<(usize, usize)> {
    for (index, byte) in buffer.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        match (buffer.get(index + 1), buffer.get(index + 2)) {
            (Some(b'\n'), _) => return Some((index, 2)),
            (Some(b'\r'), Some(b'\n')) => return Some((index, 3)),
            _ => {}
        }
    }
    None
}

fn parse_block(block: &[u8]) -> Option<SseEvent> {
    let text = String::from_utf8_lossy(block);
    let mut event = None;
    let mut data: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if let Some(value) = line.strip_prefix("data:") {
            data.push(value.strip_prefix(' ').unwrap_or(value));
        } else if let Some(value) = line.strip_prefix("event:") {
            event = Some(value.trim().to_owned());
        }
    }
    if data.is_empty() && event.is_none() {
        return None;
    }
    Some(SseEvent {
        event,
        data: data.join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(events: &[SseEvent]) -> Vec<&str> {
        events.iter().map(|event| event.data.as_str()).collect()
    }

    #[test]
    fn splits_events_on_blank_lines() {
        let mut parser = SseParser::default();
        let events = parser.push(b"data: one\n\ndata: two\n\n");
        assert_eq!(data(&events), ["one", "two"]);
    }

    #[test]
    fn keeps_event_names_and_handles_crlf() {
        let mut parser = SseParser::default();
        let events = parser.push(b"event: message_stop\r\ndata: {\"a\":1}\r\n\r\n");
        assert_eq!(
            events,
            [SseEvent {
                event: Some("message_stop".into()),
                data: "{\"a\":1}".into()
            }]
        );
    }

    #[test]
    fn waits_for_the_rest_of_an_event_split_across_chunks() {
        let mut parser = SseParser::default();
        assert!(parser.push(b"data: {\"text\":\"ha").is_empty());
        assert!(parser.push(b"lf\"}\r\n\r").is_empty());
        let events = parser.push(b"\ndata: next\n\n");
        assert_eq!(data(&events), ["{\"text\":\"half\"}", "next"]);
    }

    #[test]
    fn does_not_break_a_character_cut_in_the_middle() {
        let bytes = "data: 搁置\n\n".as_bytes();
        let mut parser = SseParser::default();
        // 在“搁”字的三个字节中间切开。
        assert!(parser.push(&bytes[..8]).is_empty());
        let events = parser.push(&bytes[8..]);
        assert_eq!(data(&events), ["搁置"]);
    }

    #[test]
    fn joins_multi_line_data_and_skips_comments() {
        let mut parser = SseParser::default();
        let events = parser.push(b": keep-alive\n\ndata: a\ndata: b\n\n");
        assert_eq!(data(&events), ["a\nb"]);
    }

    #[test]
    fn json_lines_are_split_one_by_one() {
        let mut parser = SseParser::lines();
        assert_eq!(data(&parser.push(b"{\"a\":1}\n{\"b\"")), ["{\"a\":1}"]);
        assert_eq!(data(&parser.push(b":2}\r\n\n")), ["{\"b\":2}"]);
        parser.push(b"{\"c\":3}");
        assert_eq!(parser.finish().map(|event| event.data), Some("{\"c\":3}".into()));
    }

    #[test]
    fn finish_returns_a_trailing_event_without_blank_line() {
        let mut parser = SseParser::default();
        assert!(parser.push(b"data: tail").is_empty());
        assert_eq!(parser.finish().map(|event| event.data), Some("tail".into()));
        assert_eq!(parser.finish(), None);
    }
}
