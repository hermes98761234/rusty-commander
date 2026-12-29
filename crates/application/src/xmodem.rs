//! XMODEM file transfer for the terminal: CRC or checksum, 128-byte and 1K blocks.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use crate::Stream;

const SOH: u8 = 0x01;
const STX: u8 = 0x02;
const EOT: u8 = 0x04;
const ACK: u8 = 0x06;
const NAK: u8 = 0x15;
const CAN: u8 = 0x18;
const PAD: u8 = 0x1a;
const RETRIES: usize = 10;

fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |mut crc, &b| {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
        crc
    })
}

fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0, |a, &b| a.wrapping_add(b))
}

/// `None` when nothing arrived in time.
fn byte(line: &mut dyn Stream, wait: Duration) -> io::Result<Option<u8>> {
    let end = Instant::now() + wait;
    let mut one = [0u8];
    loop {
        match line.read(&mut one) {
            Ok(1..) => return Ok(Some(one[0])),
            Ok(0) => std::thread::sleep(Duration::from_millis(2)),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
        if Instant::now() >= end {
            return Ok(None);
        }
    }
}

fn abort(line: &mut dyn Stream, why: &str) -> io::Error {
    let _ = line.write_all(&[CAN, CAN, CAN]).and_then(|()| line.flush());
    io::Error::other(why.to_string())
}

fn put(line: &mut dyn Stream, bytes: &[u8]) -> io::Result<()> {
    line.write_all(bytes)?;
    line.flush()
}

/// Sends `file`; `progress` gets the bytes sent and returns false to cancel.
pub fn xmodem_send(
    line: &mut dyn Stream,
    file: &mut dyn Read,
    progress: &mut dyn FnMut(u64) -> bool,
) -> io::Result<u64> {
    // The receiver opens: 'C' asks for CRC, NAK for the old checksum.
    let end = Instant::now() + Duration::from_secs(60);
    let crc = loop {
        match byte(line, Duration::from_secs(1))? {
            Some(b'C') => break true,
            Some(NAK) => break false,
            Some(CAN) => return Err(io::Error::other("cancelled by the other side")),
            _ if Instant::now() >= end || !progress(0) => return Err(abort(line, "no receiver answered")),
            _ => {}
        }
    };
    let (mut number, mut sent) = (1u8, 0u64);
    loop {
        let mut data = Vec::with_capacity(128);
        (&mut *file).take(128).read_to_end(&mut data)?;
        if data.is_empty() {
            break;
        }
        let real = data.len() as u64;
        data.resize(128, PAD);
        let mut block = vec![SOH, number, !number];
        block.extend(&data);
        if crc {
            block.extend(crc16(&data).to_be_bytes());
        } else {
            block.push(checksum(&data));
        }
        deliver(line, &block)?;
        number = number.wrapping_add(1);
        sent += real;
        if !progress(sent) {
            return Err(abort(line, "cancelled"));
        }
    }
    deliver(line, &[EOT])?;
    Ok(sent)
}

/// Writes a block and waits for it to be acknowledged, repeating it when asked.
fn deliver(line: &mut dyn Stream, block: &[u8]) -> io::Result<()> {
    for _ in 0..RETRIES {
        put(line, block)?;
        // Late 'C' requests can still be in the pipe; only ACK, NAK and CAN count.
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            match byte(line, Duration::from_secs(1))? {
                Some(ACK) => return Ok(()),
                Some(NAK) => break,
                Some(CAN) => return Err(io::Error::other("cancelled by the other side")),
                _ => {}
            }
        }
    }
    Err(abort(line, "too many errors"))
}

/// Receives into `file`. XMODEM has no length: the last block stays padded with `0x1A`.
pub fn xmodem_receive(
    line: &mut dyn Stream,
    file: &mut dyn Write,
    progress: &mut dyn FnMut(u64) -> bool,
) -> io::Result<u64> {
    let (mut expected, mut received, mut errors) = (1u8, 0u64, 0usize);
    let mut started = false;
    let mut crc = true;
    put(line, b"C")?;
    loop {
        if !progress(received) {
            return Err(abort(line, "cancelled"));
        }
        let head = byte(line, Duration::from_secs(3))?;
        let size = match head {
            Some(SOH) => 128,
            Some(STX) => 1024,
            Some(EOT) => {
                put(line, &[ACK])?;
                file.flush()?;
                return Ok(received);
            }
            Some(CAN) => return Err(io::Error::other("cancelled by the other side")),
            _ => {
                errors += 1;
                if errors > RETRIES * 2 {
                    return Err(abort(line, "the sender does not answer"));
                }
                if !started && errors > 3 {
                    crc = false;
                }
                put(line, if !started && crc { b"C" } else { &[NAK] })?;
                continue;
            }
        };
        let mut block = Vec::with_capacity(size + 4);
        while block.len() < 2 + size + if crc { 2 } else { 1 } {
            match byte(line, Duration::from_secs(1))? {
                Some(b) => block.push(b),
                None => break,
            }
        }
        let complete = block.len() == 2 + size + if crc { 2 } else { 1 };
        let valid = complete && block[0] == !block[1] && {
            let data = &block[2..2 + size];
            if crc {
                block[2 + size..] == crc16(data).to_be_bytes()
            } else {
                block[2 + size] == checksum(data)
            }
        };
        if !valid {
            errors += 1;
            if errors > RETRIES * 2 {
                return Err(abort(line, "too many errors"));
            }
            put(line, &[NAK])?;
            continue;
        }
        started = true;
        errors = 0;
        if block[0] == expected {
            file.write_all(&block[2..2 + size])?;
            received += size as u64;
            expected = expected.wrapping_add(1);
        } else if block[0] != expected.wrapping_sub(1) {
            return Err(abort(line, "blocks out of order"));
        }
        put(line, &[ACK])?;
    }
}
