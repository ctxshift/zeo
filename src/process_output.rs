use std::io::{self, Read};

pub(crate) fn diagnostic_tail(mut stream: impl Read) -> io::Result<Vec<u8>> {
    const LIMIT: usize = 64 * 1024;
    let mut tail = std::collections::VecDeque::<u8>::new();
    let mut truncated = false;
    let mut buffer = [0; 8192];
    loop {
        let count = match stream.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            break;
        }
        let excess = (tail.len() + count).saturating_sub(LIMIT);
        if excess > 0 {
            tail.drain(..excess);
            truncated = true;
        }
        tail.extend(&buffer[..count]);
    }
    let mut bytes = Vec::new();
    if truncated {
        bytes.extend_from_slice(b"[earlier output truncated]\n");
    }
    bytes.extend(tail);
    Ok(bytes)
}

#[cfg(test)]
mod output_tests {
    #[test]
    fn keeps_short_output_and_marks_truncated_tails() {
        use super::diagnostic_tail;
        assert_eq!(diagnostic_tail(&b"short"[..]).unwrap(), b"short");
        let mut data = vec![b'a'; 100_000];
        data.extend_from_slice(b"failure at end");
        let output = diagnostic_tail(&data[..]).unwrap();
        let retained = output
            .strip_prefix(b"[earlier output truncated]\n")
            .unwrap();
        assert_eq!(retained, &data[data.len() - 64 * 1024..]);
    }
}
