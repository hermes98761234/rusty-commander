//! The serial line behind "Terminal".

use std::io;
use std::time::Duration;

use rc_application::Stream;

/// `device [baud]`, for example `/dev/ttyUSB0 115200` or `COM3 9600`.
pub fn open_serial(spec: &str) -> io::Result<Box<dyn Stream>> {
    let mut words = spec.split_whitespace();
    let device = words.next().ok_or_else(|| io::Error::other("enter a device name"))?;
    let baud = match words.next() {
        Some(b) => b.parse().map_err(|_| io::Error::other("the speed must be a number"))?,
        None => 115_200,
    };
    let port = serialport::new(device, baud)
        .timeout(Duration::from_millis(10))
        .open()
        .map_err(|e| io::Error::other(format!("{device}: {e}")))?;
    Ok(Box::new(port))
}
