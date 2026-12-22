//! The frame codec of the NestJS TCP transport: `<length>#<json>`, with the length in UTF-16 code units.
//!
//! The codec does no I/O. A reader appends what it received to the decoder and asks for frames; a writer asks the
//! encoder for the bytes to send. The server and the client share it.

use std::{fmt, io, time::Duration};

use bytes::{Buf, BytesMut};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{Instant, timeout},
};

/// The longest prefix, `#` included: ten digits and the delimiter (rule TS1).
const MAX_PREFIX_BYTES: usize = 11;

/// How much buffer an empty decoder keeps between frames.
const RETAINED_CAPACITY: usize = 64 * 1024;

/// A frame that cannot be read or written. After one, nobody reads from the decoder any more: there is no way to find
/// the next frame after a broken one (rule TS1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FrameError {
    /// No `#` within the first 11 bytes.
    MissingDelimiter,
    /// The prefix is empty or holds something other than ASCII digits.
    InvalidPrefix,
    /// The announced length does not fit a number.
    LengthOverflow,
    /// The announced length, or the bytes received for the frame, are above the limit.
    TooLarge {
        /// The limit in bytes.
        limit: usize,
    },
    /// The text is not valid UTF-8.
    InvalidUtf8,
    /// The announced length ends in the middle of a character.
    SplitCharacter,
}

impl fmt::Display for FrameError {
    /// Describes what is wrong with the frame.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingDelimiter => {
                formatter.write_str("no `#` within the first 11 bytes of a frame")
            }
            Self::InvalidPrefix => {
                formatter.write_str("the length of a frame is empty or not made of digits")
            }
            Self::LengthOverflow => {
                formatter.write_str("the length of a frame does not fit a number")
            }
            Self::TooLarge { limit } => write!(
                formatter,
                "a frame is larger than the limit of {limit} bytes"
            ),
            Self::InvalidUtf8 => formatter.write_str("a frame is not valid UTF-8"),
            Self::SplitCharacter => {
                formatter.write_str("the length of a frame ends inside a character")
            }
        }
    }
}

impl std::error::Error for FrameError {}

/// Where the decoder is in the current frame.
#[derive(Debug, Clone, Copy)]
enum State {
    /// Reading the digits and the `#`. `scanned` bytes of the buffer are known to be digits.
    Prefix { scanned: usize },
    /// Reading the text, which starts at the front of the buffer.
    Body {
        /// The announced length in UTF-16 units.
        expected: usize,
        /// Units of the characters walked so far.
        units: usize,
        /// Bytes of the characters walked so far.
        scanned: usize,
    },
}

/// Cuts a stream of bytes into frames, incrementally. Every byte is looked at a constant number of times, so a frame
/// that arrives byte by byte costs as much as one that arrives whole.
#[derive(Debug)]
pub(crate) struct FrameDecoder {
    buffer: BytesMut,
    limit: usize,
    state: State,
}

impl FrameDecoder {
    /// Creates a decoder that accepts frames of at most `limit` bytes of text.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            buffer: BytesMut::new(),
            limit,
            state: State::Prefix { scanned: 0 },
        }
    }

    #[cfg(test)]
    /// Appends received bytes. They are looked at by the next call of [`next_frame`](Self::next_frame).
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// Returns the buffer a reader may fill directly, for example with `AsyncReadExt::read_buf`. The buffer only
    /// holds the bytes of the frame being read and of the frames behind it that arrived in the same read.
    pub(crate) fn buffer_mut(&mut self) -> &mut BytesMut {
        &mut self.buffer
    }

    /// Tells whether a frame has begun and is not complete: some of its bytes arrived, or its prefix was read.
    /// The timeouts of rule TS9 run only while this is true.
    pub(crate) fn frame_started(&self) -> bool {
        !self.buffer.is_empty() || matches!(self.state, State::Body { .. })
    }

    /// Returns the text of the next complete frame, or `None` when more bytes are needed. Call it until it returns
    /// `None` after every append: one read may hold several frames. Fails on a malformed frame; the decoder must not be
    /// used after that, which both callers obey by closing the connection. The text is not checked to be JSON.
    pub(crate) fn next_frame(&mut self) -> Result<Option<String>, FrameError> {
        let frame = self.advance();
        if frame.is_err() {
            // Nothing will be read, so nothing is worth keeping.
            self.buffer = BytesMut::new();
        }
        frame
    }

    /// Moves through the state machine as far as the buffered bytes allow.
    fn advance(&mut self) -> Result<Option<String>, FrameError> {
        if let State::Prefix { scanned } = self.state {
            match self.read_prefix(scanned)? {
                Some(expected) => {
                    self.state = State::Body {
                        expected,
                        units: 0,
                        scanned: 0,
                    }
                }
                None => return Ok(None),
            }
        }
        let State::Body {
            expected,
            mut units,
            mut scanned,
        } = self.state
        else {
            return Ok(None);
        };
        while units < expected {
            let Some(&lead) = self.buffer.get(scanned) else {
                break;
            };
            let (length, width) = match lead {
                0x00..=0x7F => (1_usize, 1_usize),
                0xC0..=0xDF => (2, 1),
                0xE0..=0xEF => (3, 1),
                0xF0..=0xF7 => (4, 2),
                _ => return Err(FrameError::InvalidUtf8),
            };
            let end = scanned
                .checked_add(length)
                .ok_or(FrameError::LengthOverflow)?;
            if end > self.limit {
                return Err(FrameError::TooLarge { limit: self.limit });
            }
            if self.buffer.len() < end {
                break;
            }
            units = units.checked_add(width).ok_or(FrameError::LengthOverflow)?;
            if units > expected {
                return Err(FrameError::SplitCharacter);
            }
            scanned = end;
        }
        if units < expected {
            self.state = State::Body {
                expected,
                units,
                scanned,
            };
            return Ok(None);
        }
        let body = self.buffer.split_to(scanned);
        let text = String::from_utf8(body.to_vec()).map_err(|_| FrameError::InvalidUtf8)?;
        self.state = State::Prefix { scanned: 0 };
        // One large message must not keep its memory for the rest of the connection.
        if self.buffer.is_empty() && self.buffer.capacity() > RETAINED_CAPACITY {
            self.buffer = BytesMut::new();
        }
        Ok(Some(text))
    }

    /// Reads the prefix at the front of the buffer and removes it. Returns the announced length, or `None` when the
    /// `#` has not arrived. `scanned` bytes are already known to be digits.
    fn read_prefix(&mut self, scanned: usize) -> Result<Option<usize>, FrameError> {
        let mut position = scanned;
        loop {
            let Some(&byte) = self.buffer.get(position) else {
                self.state = State::Prefix { scanned: position };
                return Ok(None);
            };
            match byte {
                b'0'..=b'9' => {
                    position = position.saturating_add(1);
                    if position >= MAX_PREFIX_BYTES {
                        return Err(FrameError::MissingDelimiter);
                    }
                }
                b'#' if position == 0 => return Err(FrameError::InvalidPrefix),
                b'#' => break,
                _ => return Err(FrameError::InvalidPrefix),
            }
        }
        let mut length: u64 = 0;
        for &digit in self.buffer.iter().take(position) {
            length = length
                .checked_mul(10)
                .and_then(|value| value.checked_add(u64::from(digit.wrapping_sub(b'0'))))
                .ok_or(FrameError::LengthOverflow)?;
        }
        let length = usize::try_from(length).map_err(|_| FrameError::LengthOverflow)?;
        // Checked before anything of the body is buffered: a text of this many units has at least as many bytes.
        if length > self.limit {
            return Err(FrameError::TooLarge { limit: self.limit });
        }
        self.buffer.advance(position.saturating_add(1));
        Ok(Some(length))
    }
}

/// Writes a frame: the length of `json` in UTF-16 units, `#`, and the text. Fails when the text is larger than
/// `limit` bytes.
pub(crate) fn encode_frame(json: &str, limit: usize) -> Result<Vec<u8>, FrameError> {
    if json.len() > limit {
        return Err(FrameError::TooLarge { limit });
    }
    // Text of one byte per character, the usual case, is counted at the speed of the standard library.
    let units = if json.is_ascii() {
        json.len()
    } else {
        json.chars()
            .try_fold(0_usize, |sum, character| {
                sum.checked_add(character.len_utf16())
            })
            .ok_or(FrameError::LengthOverflow)?
    };
    let prefix = units.to_string();
    let capacity = prefix
        .len()
        .checked_add(1)
        .and_then(|size| size.checked_add(json.len()))
        .ok_or(FrameError::LengthOverflow)?;
    let mut frame = Vec::with_capacity(capacity);
    frame.extend_from_slice(prefix.as_bytes());
    frame.push(b'#');
    frame.extend_from_slice(json.as_bytes());
    Ok(frame)
}

/// How long a started frame may stay silent before the connection is closed (rule TS9, `incompleteMessageTimeout`).
pub(crate) const INCOMPLETE_FRAME_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a frame may take from its first byte to its last (rule TS9, `messageReceiveTimeout`).
pub(crate) const FRAME_RECEIVE_TIMEOUT: Duration = Duration::from_secs(300);

/// How long a peer may accept not a single byte while something waits to be written, before it counts as gone
/// (rules TS4 and CL4; NestJS: `drainTimeout`, which the client does not have).
pub(crate) const WRITE_STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a side that has sent its last frame waits for the peer to close, reading and discarding what it sends
/// (rule TS7). Closing a socket that has unread input resets the connection, and the peer may lose what it has not
/// read yet.
pub(crate) const LINGER: Duration = Duration::from_secs(1);

/// Why bytes cannot be written to a peer.
#[derive(Debug)]
pub(crate) enum WriteError {
    /// The peer accepted nothing for 30 seconds.
    Stalled,
    /// The connection failed.
    Io(io::Error),
}

impl fmt::Display for WriteError {
    /// Describes why writing stopped.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stalled => formatter.write_str("the peer accepted no data for 30 seconds"),
            Self::Io(error) => write!(formatter, "writing failed: {error}"),
        }
    }
}

impl std::error::Error for WriteError {}

/// Writes all of `bytes`. The limit of 30 seconds is for each step without progress, not for the whole: a peer that
/// reads slowly but steadily is given the time it needs (rules TS4 and CL4).
pub(crate) async fn write_all_steady<W: AsyncWrite + Unpin>(
    writer: &mut W,
    mut bytes: &[u8],
) -> Result<(), WriteError> {
    while !bytes.is_empty() {
        match timeout(WRITE_STALL_TIMEOUT, writer.write(bytes)).await {
            Err(_) => return Err(WriteError::Stalled),
            Ok(Err(error)) => return Err(WriteError::Io(error)),
            Ok(Ok(0)) => return Err(WriteError::Io(io::ErrorKind::WriteZero.into())),
            Ok(Ok(written)) => bytes = bytes.get(written..).unwrap_or_default(),
        }
    }
    Ok(())
}

/// Reads and discards until the peer closes its side or `limit` has passed, whichever comes first. Call it after the
/// last frame was written and the writing side was shut down: the peer sees the end, finishes and closes.
pub(crate) async fn discard_until_closed<R: AsyncRead + Unpin>(reader: &mut R, limit: Duration) {
    let mut scratch = [0_u8; 8192];
    let discard = async {
        loop {
            match reader.read(&mut scratch).await {
                Ok(read) if read > 0 => {}
                _ => return,
            }
        }
    };
    // The result tells only whether the peer was quicker than the limit, which changes nothing.
    let _ = timeout(limit, discard).await;
}

/// Why a [`FrameReader`] cannot deliver another frame.
#[derive(Debug)]
pub(crate) enum ReadError {
    /// The bytes do not form a frame.
    Frame(FrameError),
    /// The connection failed.
    Io(io::Error),
    /// A started frame was silent for 30 seconds.
    Stalled,
    /// A frame took 300 seconds to arrive.
    TooSlow,
    /// The peer closed the connection in the middle of a frame.
    Truncated,
}

impl fmt::Display for ReadError {
    /// Describes why reading stopped.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Frame(error) => error.fmt(formatter),
            Self::Io(error) => write!(formatter, "reading failed: {error}"),
            Self::Stalled => formatter.write_str("a frame stopped arriving for 30 seconds"),
            Self::TooSlow => formatter.write_str("a frame took more than 300 seconds to arrive"),
            Self::Truncated => {
                formatter.write_str("the connection closed in the middle of a frame")
            }
        }
    }
}

impl std::error::Error for ReadError {}

/// Reads frames from a byte stream. [`next`](Self::next) is cancel safe: dropping it, for example in a
/// `tokio::select!`, loses no byte, because everything read lives in the decoder this value owns.
#[derive(Debug)]
pub(crate) struct FrameReader<R> {
    reader: R,
    decoder: FrameDecoder,
    /// What is left of the 300 seconds the frame being read may still take.
    receive_left: Duration,
}

impl<R: AsyncRead + Unpin> FrameReader<R> {
    /// Creates a reader that accepts frames of at most `limit` bytes of text.
    pub(crate) fn new(reader: R, limit: usize) -> Self {
        Self {
            reader,
            decoder: FrameDecoder::new(limit),
            receive_left: FRAME_RECEIVE_TIMEOUT,
        }
    }

    /// Returns the stream, for reading what is left after the last frame.
    pub(crate) fn stream_mut(&mut self) -> &mut R {
        &mut self.reader
    }

    /// Returns the text of the next frame, or `None` when the peer closed the connection between two frames.
    ///
    /// The timeouts of rule TS9 run only while a frame has begun and only inside this call, so time in which the
    /// caller does not ask for a frame, for example while it waits for room to run a message (rule TS3), does not
    /// count. A connection that is idle between frames waits for ever.
    pub(crate) async fn next(&mut self) -> Result<Option<String>, ReadError> {
        loop {
            if let Some(text) = self.decoder.next_frame().map_err(ReadError::Frame)? {
                self.receive_left = FRAME_RECEIVE_TIMEOUT;
                return Ok(Some(text));
            }
            let read = if self.decoder.frame_started() {
                self.read_started_frame().await?
            } else {
                self.receive_left = FRAME_RECEIVE_TIMEOUT;
                self.reader
                    .read_buf(self.decoder.buffer_mut())
                    .await
                    .map_err(ReadError::Io)?
            };
            if read == 0 {
                return if self.decoder.frame_started() {
                    Err(ReadError::Truncated)
                } else {
                    Ok(None)
                };
            }
        }
    }

    /// Reads more of a frame that has begun, within the two time limits of rule TS9.
    async fn read_started_frame(&mut self) -> Result<usize, ReadError> {
        let wait = INCOMPLETE_FRAME_TIMEOUT.min(self.receive_left);
        let began = Instant::now();
        let read = timeout(wait, self.reader.read_buf(self.decoder.buffer_mut())).await;
        self.receive_left = self.receive_left.saturating_sub(began.elapsed());
        match read {
            Ok(result) => result.map_err(ReadError::Io),
            Err(_) if self.receive_left.is_zero() => Err(ReadError::TooSlow),
            Err(_) => Err(ReadError::Stalled),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: usize = 16 * 1024 * 1024;

    /// Feeds `bytes` in one piece and collects every frame, then the error if any.
    fn decode_all(bytes: &[u8], limit: usize) -> (Vec<String>, Option<FrameError>) {
        let mut decoder = FrameDecoder::new(limit);
        decoder.push(bytes);
        let mut frames = Vec::new();
        loop {
            match decoder.next_frame() {
                Ok(Some(frame)) => frames.push(frame),
                Ok(None) => return (frames, None),
                Err(error) => return (frames, Some(error)),
            }
        }
    }

    /// Feeds `chunks` one after the other and collects every frame, then the error if any.
    fn decode_chunks<'a>(
        chunks: impl IntoIterator<Item = &'a [u8]>,
        limit: usize,
    ) -> (Vec<String>, Option<FrameError>) {
        let mut decoder = FrameDecoder::new(limit);
        let mut frames = Vec::new();
        for chunk in chunks {
            decoder.push(chunk);
            loop {
                match decoder.next_frame() {
                    Ok(Some(frame)) => frames.push(frame),
                    Ok(None) => break,
                    Err(error) => return (frames, Some(error)),
                }
            }
        }
        (frames, None)
    }

    /// The vectors captured from NestJS 12.7.4.
    const CAPTURED: &[(&str, &str)] = &[
        (
            r#"42#{"response":3,"isDisposed":true,"id":"x1"}"#,
            r#"{"response":3,"isDisposed":true,"id":"x1"}"#,
        ),
        (
            r#"46#{"response":"é😀","isDisposed":true,"id":"x1"}"#,
            r#"{"response":"é😀","isDisposed":true,"id":"x1"}"#,
        ),
        (
            r#"29#{"isDisposed":true,"id":"x1"}"#,
            r#"{"isDisposed":true,"id":"x1"}"#,
        ),
        (
            r#"70#{"err":{"status":"error","message":"bad"},"isDisposed":true,"id":"x1"}"#,
            r#"{"err":{"status":"error","message":"bad"},"isDisposed":true,"id":"x1"}"#,
        ),
        (
            r#"104#{"id":"x1","status":"error","err":"There is no matching message handler defined in the remote service."}"#,
            r#"{"id":"x1","status":"error","err":"There is no matching message handler defined in the remote service."}"#,
        ),
        (
            r#"46#{"pattern":"{\"a\":2,\"b\":1}","data":{"k":1}}"#,
            r#"{"pattern":"{\"a\":2,\"b\":1}","data":{"k":1}}"#,
        ),
    ];

    /// WF1, WF2: every captured frame decodes whole, and encodes back to the same bytes.
    #[test]
    fn wf2_captured_frames_round_trip() {
        for (bytes, text) in CAPTURED {
            let (frames, error) = decode_all(bytes.as_bytes(), LIMIT);
            assert_eq!((frames, error), (vec![(*text).to_owned()], None), "{bytes}");
            assert_eq!(
                encode_frame(text, LIMIT).unwrap(),
                bytes.as_bytes(),
                "{bytes}"
            );
        }
    }

    /// WF2-c: the captured read with two frames and the last, in one piece.
    #[test]
    fn wf2_c_three_frames_in_one_read() {
        let bytes = r#"24#{"response":1,"id":"x1"}24#{"response":2,"id":"x1"}42#{"response":3,"isDisposed":true,"id":"x1"}"#;
        let (frames, error) = decode_all(bytes.as_bytes(), LIMIT);
        assert_eq!(error, None);
        assert_eq!(frames.len(), 3);
        assert!(frames[2].contains("isDisposed"));
    }

    /// WF2-c: a frame and a half gives one frame, and the half waits for its end.
    #[test]
    fn wf2_c_a_half_frame_waits() {
        let bytes = r#"24#{"response":1,"id":"x1"}24#{"response":2"#;
        let mut decoder = FrameDecoder::new(LIMIT);
        decoder.push(bytes.as_bytes());
        assert!(decoder.next_frame().unwrap().is_some());
        assert!(decoder.frame_started());
        assert_eq!(decoder.next_frame().unwrap(), None);
        decoder.push(br#","id":"x1"}"#);
        assert_eq!(
            decoder.next_frame().unwrap().as_deref(),
            Some(r#"{"response":2,"id":"x1"}"#)
        );
        assert!(!decoder.frame_started());
    }

    /// WF2-a and WF2-b: texts with 1, 2, 3 and 4-byte characters are cut at every split point, and byte by byte.
    #[test]
    fn wf2_b_every_split_point() {
        let texts = ["\"é\"", "\"漢\"", "\"😀\"", "{\"k\":\"aé漢😀z\"}", "{}"];
        for text in texts {
            let frame = encode_frame(text, LIMIT).unwrap();
            let doubled = [frame.as_slice(), frame.as_slice()].concat();
            for split in 0..=doubled.len() {
                let (head, tail) = doubled.split_at(split);
                let (frames, error) = decode_chunks([head, tail], LIMIT);
                assert_eq!(
                    (frames, error),
                    (vec![text.to_owned(); 2], None),
                    "{text} split at {split}"
                );
            }
            let (frames, error) = decode_chunks(doubled.chunks(1), LIMIT);
            assert_eq!(
                (frames, error),
                (vec![text.to_owned(); 2], None),
                "{text} byte by byte"
            );
        }
    }

    /// WF2-a: the prefix counts UTF-16 units.
    #[test]
    fn wf2_a_prefix_counts_units() {
        assert_eq!(encode_frame("\"é\"", LIMIT).unwrap(), "3#\"é\"".as_bytes());
        assert_eq!(
            encode_frame("\"漢\"", LIMIT).unwrap(),
            "3#\"漢\"".as_bytes()
        );
        assert_eq!(
            encode_frame("\"😀\"", LIMIT).unwrap(),
            "4#\"😀\"".as_bytes()
        );
        assert_eq!(encode_frame("", LIMIT).unwrap(), b"0#");
    }

    /// WF2-d: a prefix that counts bytes instead of units either ends inside a character or desynchronises.
    #[test]
    fn wf2_d_prefix_of_bytes_is_an_error() {
        // `"é"` is 4 bytes but 3 units: the frame takes the `2` of the next one, and its `#` is no prefix.
        let (frames, error) = decode_all("4#\"é\"2#{}".as_bytes(), LIMIT);
        assert_eq!(
            (frames, error),
            (vec!["\"é\"2".to_owned()], Some(FrameError::InvalidPrefix))
        );
        let (_, error) = decode_all("2#\"😀\"".as_bytes(), LIMIT);
        assert_eq!(error, Some(FrameError::SplitCharacter));
    }

    /// TS1-a: malformed prefixes.
    #[test]
    fn ts1_a_malformed_prefixes() {
        let cases: [(&[u8], FrameError); 7] = [
            (b"abc#{}", FrameError::InvalidPrefix),
            (b"#{}", FrameError::InvalidPrefix),
            (b"-1#", FrameError::InvalidPrefix),
            (b"+5#", FrameError::InvalidPrefix),
            (b" 5#", FrameError::InvalidPrefix),
            (b"99999999999999999999#", FrameError::MissingDelimiter),
            (b"123456789012", FrameError::MissingDelimiter),
        ];
        for (bytes, expected) in cases {
            assert_eq!(
                decode_all(bytes, LIMIT).1,
                Some(expected),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
        // Ten digits and a delimiter is the longest prefix; it is over the limit but not malformed.
        assert_eq!(
            decode_all(b"9999999999#", LIMIT).1,
            Some(FrameError::TooLarge { limit: LIMIT })
        );
        // The error shows up as soon as it is certain, before a delimiter could arrive.
        assert_eq!(
            decode_all(b"1234567890 ", LIMIT).1,
            Some(FrameError::InvalidPrefix)
        );
        assert_eq!(
            decode_all(b"12345678901", LIMIT).1,
            Some(FrameError::MissingDelimiter)
        );
    }

    /// TS1-b and TS1-c: limits are checked on the announced length and on the bytes received.
    #[test]
    fn ts1_b_c_limits() {
        // Announced above the limit: an error before any body byte exists.
        assert_eq!(
            decode_all(b"1025#", 1024).1,
            Some(FrameError::TooLarge { limit: 1024 })
        );
        assert_eq!(decode_all(b"1024#", 1024), (Vec::new(), None));
        // Few units, many bytes: 600 characters of 3 bytes are 600 units but 1800 bytes.
        let body = "漢".repeat(600);
        let bytes = format!("600#{body}");
        assert_eq!(
            decode_all(bytes.as_bytes(), 1024).1,
            Some(FrameError::TooLarge { limit: 1024 })
        );
        // The same frame whole is fine with a limit that holds it.
        assert_eq!(decode_all(bytes.as_bytes(), 1800).0, vec![body]);
        // An encoder refuses what a peer would refuse.
        assert_eq!(
            encode_frame("abcd", 3),
            Err(FrameError::TooLarge { limit: 3 })
        );
        assert!(encode_frame("abc", 3).is_ok());
        // The buffer stops growing at the limit even when bytes keep coming: the error comes with the first excess.
        let mut decoder = FrameDecoder::new(8);
        decoder.push(b"100#");
        assert!(decoder.next_frame().is_err());
        assert!(decoder.buffer_mut().is_empty());
    }

    /// TS1-d: invalid UTF-8, a length ending inside a character, short and long lengths.
    #[test]
    fn ts1_d_bad_text() {
        assert_eq!(
            decode_all(b"2#\xFF\xFE", LIMIT).1,
            Some(FrameError::InvalidUtf8)
        );
        assert_eq!(
            decode_all(b"1#\x80", LIMIT).1,
            Some(FrameError::InvalidUtf8)
        );
        assert_eq!(
            decode_all(b"1#\xC3(", LIMIT).1,
            Some(FrameError::InvalidUtf8)
        );
        assert_eq!(
            decode_all(b"1#\xC0\x80", LIMIT).1,
            Some(FrameError::InvalidUtf8)
        );
        assert_eq!(
            decode_all(b"3#\xF8\x88\x80\x80\x80", LIMIT).1,
            Some(FrameError::InvalidUtf8)
        );
        assert_eq!(
            decode_all("1#😀".as_bytes(), LIMIT).1,
            Some(FrameError::SplitCharacter)
        );
        assert_eq!(
            decode_all("2#a😀".as_bytes(), LIMIT).1,
            Some(FrameError::SplitCharacter)
        );
        // Valid at the frame level; the JSON check belongs to the packet.
        assert_eq!(
            decode_all(b"2#[]1#50#", LIMIT),
            (vec!["[]".to_owned(), "5".to_owned(), String::new()], None)
        );
    }

    /// After an error the decoder keeps no bytes.
    #[test]
    fn a_failed_decoder_keeps_nothing() {
        let mut decoder = FrameDecoder::new(LIMIT);
        decoder.push(b"x#");
        assert_eq!(decoder.next_frame(), Err(FrameError::InvalidPrefix));
        assert!(decoder.buffer_mut().is_empty());
        assert!(!FrameError::InvalidPrefix.to_string().is_empty());
    }

    /// TS9: a frame has begun after its first byte, after its prefix, and until its last byte; never between frames.
    #[test]
    fn ts9_frame_started() {
        let mut decoder = FrameDecoder::new(LIMIT);
        assert!(!decoder.frame_started());
        decoder.push(b"2");
        assert_eq!(decoder.next_frame().unwrap(), None);
        assert!(decoder.frame_started());
        decoder.push(b"#");
        assert_eq!(decoder.next_frame().unwrap(), None);
        assert!(decoder.frame_started(), "prefix read, body not started");
        decoder.push(b"{");
        assert_eq!(decoder.next_frame().unwrap(), None);
        decoder.push(b"}");
        assert_eq!(decoder.next_frame().unwrap().as_deref(), Some("{}"));
        assert!(!decoder.frame_started());
    }

    /// The reader may fill the buffer itself.
    #[test]
    fn a_reader_can_fill_the_buffer_directly() {
        let mut decoder = FrameDecoder::new(LIMIT);
        decoder.buffer_mut().extend_from_slice(b"2#{}");
        assert_eq!(decoder.next_frame().unwrap().as_deref(), Some("{}"));
    }

    /// A deterministic generator of numbers (xorshift64), so that the fuzz loop is repeatable.
    struct Random(u64);

    impl Random {
        /// Returns the next number.
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        /// Returns a number below `bound`, which must not be 0.
        fn below(&mut self, bound: usize) -> usize {
            usize::try_from(self.next() % u64::try_from(bound).unwrap_or(1)).unwrap_or(0)
        }
    }

    /// Fuzz: random bytes and mutated frames, in random pieces, never panic, stop growing the buffer beyond the
    /// limit and a chunk, and valid frames survive any cutting.
    #[test]
    fn fuzz_random_input_never_panics() {
        let started = std::time::Instant::now();
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let alphabet = ["a", "é", "漢", "😀", "\"", "{", "}", "0", "#"];
        for round in 0..4000_usize {
            let limit = 1 + random.below(300);
            let mut stream: Vec<u8> = Vec::new();
            let mut expected: Vec<String> = Vec::new();
            for _ in 0..random.below(4) {
                let text: String = (0..random.below(40))
                    .map(|_| alphabet[random.below(alphabet.len())])
                    .collect();
                if let Ok(frame) = encode_frame(&text, limit) {
                    stream.extend_from_slice(&frame);
                    expected.push(text);
                }
            }
            let corrupt = round % 2 == 0;
            if corrupt {
                for _ in 0..1 + random.below(4) {
                    let kind = random.below(3);
                    let at = random.below(stream.len().max(1));
                    let byte = u8::try_from(random.next() & 0xFF).unwrap_or(0);
                    match kind {
                        0 if at < stream.len() => stream[at] = byte,
                        1 => stream.insert(at, byte),
                        _ => stream.truncate(at),
                    }
                }
                for _ in 0..random.below(24) {
                    stream.push(u8::try_from(random.next() & 0xFF).unwrap_or(0));
                }
            }
            let mut decoder = FrameDecoder::new(limit);
            let mut frames = Vec::new();
            let mut failed = false;
            let mut rest = stream.as_slice();
            while !rest.is_empty() && !failed {
                let take = 1 + random.below(rest.len().min(17));
                let (chunk, tail) = rest.split_at(take);
                rest = tail;
                decoder.push(chunk);
                loop {
                    match decoder.next_frame() {
                        Ok(Some(frame)) => frames.push(frame),
                        Ok(None) => break,
                        Err(_) => {
                            failed = true;
                            break;
                        }
                    }
                }
                assert!(decoder.buffer_mut().len() <= limit + MAX_PREFIX_BYTES + 4);
            }
            if !corrupt {
                assert_eq!((frames, failed), (expected, false), "round {round}");
            }
            assert!(started.elapsed().as_secs() < 5, "the fuzz loop is too slow");
        }
    }

    /// A frame of 1 MiB that arrives byte by byte is decoded in a time of the same order as one that arrives whole.
    #[test]
    fn a_large_frame_byte_by_byte_is_linear() {
        let text = format!("\"{}\"", "漢a😀".repeat(100_000));
        let frame = encode_frame(&text, LIMIT).unwrap();
        let started = std::time::Instant::now();
        let (frames, error) = decode_chunks(frame.chunks(1), LIMIT);
        assert_eq!((frames, error), (vec![text], None));
        assert!(
            started.elapsed().as_secs() < 5,
            "byte by byte decoding is too slow"
        );
    }

    /// Cancel safety: a `next` that is dropped in a `select!` loses nothing, however the bytes arrive.
    #[tokio::test(start_paused = true)]
    async fn next_is_cancel_safe() {
        use tokio::io::AsyncWriteExt;

        let (mut client, server) = tokio::io::duplex(64);
        let mut reader = FrameReader::new(server, LIMIT);
        let text = r#"{"a":"é😀","b":[1,2,3]}"#;
        let bytes = encode_frame(text, LIMIT).unwrap();
        let mut found = Vec::new();
        for byte in bytes.iter().chain(bytes.iter()) {
            client.write_all(std::slice::from_ref(byte)).await.unwrap();
            tokio::select! {
                frame = reader.next() => found.push(frame.unwrap().unwrap()),
                () = tokio::time::sleep(std::time::Duration::from_millis(1)) => {}
            }
        }
        // The frame is complete only when its last byte has been read; ask once more for it.
        if found.len() < 2 {
            tokio::select! {
                frame = reader.next() => found.push(frame.unwrap().unwrap()),
                () = tokio::time::sleep(std::time::Duration::from_millis(1)) => {}
            }
        }
        assert_eq!(found, [text, text]);
    }

    /// The end of the stream between frames is `None`, in the middle of one an error.
    #[tokio::test]
    async fn end_of_stream() {
        let mut reader = FrameReader::new(&b"2#{}"[..], LIMIT);
        assert_eq!(reader.next().await.unwrap().as_deref(), Some("{}"));
        assert!(reader.next().await.unwrap().is_none());
        let mut reader = FrameReader::new(&b"9#{}"[..], LIMIT);
        assert!(matches!(reader.next().await, Err(ReadError::Truncated)));
    }

    /// TS9: the two limits tell their errors apart.
    #[tokio::test(start_paused = true)]
    async fn ts9_limits_have_their_own_errors() {
        use tokio::io::AsyncWriteExt;

        let (mut client, server) = tokio::io::duplex(64);
        let mut reader = FrameReader::new(server, LIMIT);
        client.write_all(b"10#ab").await.unwrap();
        assert!(matches!(reader.next().await, Err(ReadError::Stalled)));

        let (mut client, server) = tokio::io::duplex(64);
        let mut reader = FrameReader::new(server, LIMIT);
        client.write_all(b"1000#").await.unwrap();
        let feeder = async {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(25)).await;
                if client.write_all(b"a").await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            result = reader.next() => assert!(matches!(result, Err(ReadError::TooSlow))),
            () = feeder => {}
        }
    }

    /// M1: a peer that reads slowly but steadily is never cut, however long the whole write takes.
    #[tokio::test(start_paused = true)]
    async fn a_slow_but_steady_reader_is_given_time() {
        let (mut peer, mut local) = tokio::io::duplex(10);
        let reader = async move {
            let mut received = 0;
            let mut chunk = [0_u8; 10];
            while received < 100 {
                tokio::time::sleep(Duration::from_secs(10)).await;
                received += peer.read(&mut chunk).await.unwrap();
            }
            received
        };
        let begun = Instant::now();
        let (written, received) = tokio::join!(write_all_steady(&mut local, &[7_u8; 100]), reader);
        written.unwrap();
        assert_eq!(received, 100);
        assert!(begun.elapsed() > WRITE_STALL_TIMEOUT);
    }

    /// M1: a peer that accepts nothing for 30 seconds is cut, and one that is gone is an error.
    #[tokio::test(start_paused = true)]
    async fn a_peer_that_accepts_nothing_is_cut() {
        let (_peer, mut local) = tokio::io::duplex(10);
        let begun = Instant::now();
        let result = write_all_steady(&mut local, &[7_u8; 100]).await;
        assert!(matches!(result, Err(WriteError::Stalled)), "{result:?}");
        assert_eq!(begun.elapsed(), WRITE_STALL_TIMEOUT);
        let (peer, mut local) = tokio::io::duplex(10);
        drop(peer);
        let result = write_all_steady(&mut local, &[7_u8; 100]).await;
        assert!(matches!(result, Err(WriteError::Io(_))), "{result:?}");
        assert!(!result.unwrap_err().to_string().is_empty());
    }

    /// S6: discarding ends when the peer closes, and otherwise at the limit.
    #[tokio::test(start_paused = true)]
    async fn discarding_ends_at_the_close_or_the_limit() {
        let (mut peer, mut local) = tokio::io::duplex(64);
        peer.write_all(b"unread").await.unwrap();
        drop(peer);
        let begun = Instant::now();
        discard_until_closed(&mut local, LINGER).await;
        assert_eq!(begun.elapsed(), Duration::ZERO);
        let (_peer, mut local) = tokio::io::duplex(64);
        discard_until_closed(&mut local, LINGER).await;
        assert_eq!(begun.elapsed(), LINGER);
    }
}
