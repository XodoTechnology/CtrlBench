//! Console controller profile table: maps USB VID:PID to the report
//! layouts we know how to parse.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    DualSense,
    DualSenseEdge,
    DualShock4,
    XboxBt,
    SwitchPro,
    JoyCon,
    Unknown,
}

impl Profile {
    pub fn label(&self) -> &'static str {
        match self {
            Profile::DualSense => "DualSense (PS5)",
            Profile::DualSenseEdge => "DualSense Edge",
            Profile::DualShock4 => "DualShock 4 (PS4)",
            Profile::XboxBt => "Xbox One / Series (Bluetooth)",
            Profile::SwitchPro => "Nintendo Switch Pro",
            Profile::JoyCon => "Nintendo Joy-Con",
            Profile::Unknown => "unknown",
        }
    }
}

/// Look up the profile for a USB vendor/product id pair.
pub fn profile_for(vid: u16, pid: u16) -> Profile {
    match (vid, pid) {
        // Sony
        (0x054C, 0x0CE6) => Profile::DualSense,
        (0x054C, 0x0DF2) => Profile::DualSenseEdge,
        (0x054C, 0x05C4) => Profile::DualShock4, // USB
        (0x054C, 0x09CC) => Profile::DualShock4, // Bluetooth
        // Microsoft Xbox One / Series over Bluetooth (USB uses XInput/GIP,
        // not a HID gamepad we can read this way).
        (0x045E, 0x02E0)
        | (0x045E, 0x02FD)
        | (0x045E, 0x0B05)
        | (0x045E, 0x0B0C)
        | (0x045E, 0x0B13)
        | (0x045E, 0x0B20)
        | (0x045E, 0x0B21)
        | (0x045E, 0x0B22) => Profile::XboxBt,
        // Nintendo
        (0x057E, 0x2009) => Profile::SwitchPro,
        (0x057E, 0x2006) | (0x057E, 0x2007) | (0x057E, 0x200E) => Profile::JoyCon,
        _ => Profile::Unknown,
    }
}
