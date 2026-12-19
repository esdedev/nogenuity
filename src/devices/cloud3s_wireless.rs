//! Cloud III S Wireless, via its 2.4 GHz receiver. See docs/PROTOCOL.md.

use std::time::Duration;

use super::every::Every;
use super::{Band, Caps, Headset, Model, Status};
use crate::eq::{FIXED_GAIN_LIMIT, GRID};
use crate::hid::{HidError, HidLink, Res};
use crate::i18n::t;

const REPORT_ID: u8 = 0x0C;
const GET: u8 = 1;
const SET: u8 = 0;
const LINK: u8 = 0x02;
const MIC_MUTE: u8 = 0x04;
const BATTERY: u8 = 0x06;
const VOICE_PROMPTS_SET: u8 = 0x0B;
const SIDETONE_SET: u8 = 0x0D;
const VOICE_PROMPTS_GET: u8 = 0x14;
const SIDETONE_GET: u8 = 0x16;
const SIDETONE_LEVEL_SET: u8 = 0x44;
const SIDETONE_LEVEL_GET: u8 = 0x45;
const CHARGING: u8 = 0x48;
const AUTO_OFF_SET: u8 = 0x4A;
const AUTO_OFF_GET: u8 = 0x4B;
const EQ_BAND_SET: u8 = 0x5F;
const AUTO_OFF: &[u8] = &[0, 10, 20, 30];
const SIDETONE_GAIN_MIN: i8 = -6;
const SIDETONE_GAIN_MAX: i8 = 6;
const SIDETONE_LEVEL_MAX: u8 = (SIDETONE_GAIN_MAX - SIDETONE_GAIN_MIN) as u8;

pub const MODEL: Model = Model {
    name: "HyperX Cloud III S Wireless",
    vid: 0x03F0,
    pid: 0x02CC,
    interface: 3,
    report_len: 64,
    usage_page: 0x01C0,
    collection: 5,
    feature_reports: false,
    caps: Caps {
        sidetone: true,
        mic_mute_status: true,
        battery: true,
        eq_bands: GRID.len() as u8,
        fixed_eq: true,
        sidetone_level_max: SIDETONE_LEVEL_MAX,
        sidetone_level_zero: (-SIDETONE_GAIN_MIN) as u8,
        auto_off: AUTO_OFF,
        voice_prompts: true,
        ..Caps::NONE
    },
    tested: cfg!(windows),
    connect: |model, link| {
        let reader = link.start_reader();
        Box::new(Cloud3sWireless {
            model,
            link,
            reader,
            battery: Every::new(Duration::from_secs(30)),
            auto_off: Every::new(Duration::from_secs(60)),
        })
    },
};

pub const MODEL_06BE: Model = Model {
    pid: 0x06BE,
    tested: false,
    // Mic monitoring gain has only been confirmed on the 02CC receiver.
    caps: Caps {
        sidetone_level_max: 0,
        sidetone_level_zero: 0,
        ..MODEL.caps
    },
    ..MODEL
};

fn eq_args(index: usize, gain: f32) -> [u8; 4] {
    let [hi, lo] = ((gain * 100.0).round() as i16).to_be_bytes();
    [index as u8, hi, lo, u8::from(index == GRID.len() - 1)]
}

fn sidetone_level(byte: u8) -> Option<u8> {
    let gain = byte as i8;
    (SIDETONE_GAIN_MIN..=SIDETONE_GAIN_MAX)
        .contains(&gain)
        .then(|| (gain - SIDETONE_GAIN_MIN) as u8)
}

fn sidetone_byte(level: u8) -> Option<u8> {
    (level <= SIDETONE_LEVEL_MAX).then(|| (level as i8 + SIDETONE_GAIN_MIN) as u8)
}

struct Cloud3sWireless {
    model: &'static Model,
    link: HidLink,
    reader: bool,
    battery: Every<(Option<u8>, bool)>,
    auto_off: Every<Option<u8>>,
}

impl Cloud3sWireless {
    fn send(&self, access: u8, opcode: u8, args: &[u8]) -> Res<()> {
        let mut report = self.link.report(REPORT_ID);
        let request = report.get_mut(..6 + args.len()).ok_or(HidError(t().rejected))?;
        request[..6].copy_from_slice(&[REPORT_ID, 0x02, 0x03, access, 0, opcode]);
        request[6..].copy_from_slice(args);
        self.link.send(&report, REPORT_ID)?;
        std::thread::sleep(Duration::from_millis(10));
        Ok(())
    }

    fn query(&self, opcode: u8, len: usize) -> Res<Vec<u8>> {
        if !self.reader {
            return Err(HidError(t().no_status));
        }
        let _lock = self.link.lock()?;
        self.link.drain_reader();
        self.send(GET, opcode, &[])?;
        let header = [REPORT_ID, 0x02, 0x03, GET, 0, opcode];
        self.link
            .read_reply(Duration::from_secs(1), |r| r.starts_with(&header) && r.len() >= 6 + len)
            .ok_or(HidError(t().no_status))
    }

    fn byte(&self, opcode: u8) -> Res<u8> {
        Ok(self.query(opcode, 1)?[6])
    }

    fn read_switch(&self, opcode: u8) -> Res<bool> {
        match self.byte(opcode)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(HidError(t().no_status)),
        }
    }

    fn connected(&self) -> Res<bool> {
        Ok(self.byte(LINK)? == 0x02)
    }

    fn write(&self, opcode: u8, args: &[u8]) -> Res<()> {
        let _lock = self.link.lock()?;
        self.send(SET, opcode, args)
    }

    fn set_byte(&self, get: u8, set: u8, value: u8) -> Res<bool> {
        if !self.connected()? || self.byte(get).is_ok_and(|current| current == value) {
            return Ok(false);
        }
        self.write(set, &[value])?;
        Ok(true)
    }

    fn read_auto_off(&self) -> Option<u8> {
        let reply = self.query(AUTO_OFF_GET, 2).ok()?;
        let seconds = u16::from_be_bytes([reply[6], reply[7]]);
        let seconds = if seconds == 0x7AC0 { 0 } else { seconds };
        AUTO_OFF.iter().copied().find(|&minutes| u16::from(minutes) * 60 == seconds)
    }
}

impl Headset for Cloud3sWireless {
    fn model(&self) -> &'static Model {
        self.model
    }

    fn firmware(&self) -> u16 {
        self.link.firmware
    }

    fn status(&self) -> Res<Status> {
        if !self.connected()? {
            self.battery.clear();
            self.auto_off.clear();
            return Ok(Status {
                asleep: true,
                ..Status::default()
            });
        }
        let mic_muted = self.read_switch(MIC_MUTE)?;
        let sidetone = self.read_switch(SIDETONE_GET)?;
        let (battery, charging) = self
            .battery
            .get(|| {
                let level = self.byte(BATTERY).ok().filter(|&v| v <= 100);
                Some((level, self.byte(CHARGING).is_ok_and(|v| v == 1)))
            })
            .unwrap_or_default();
        let level = (self.model.caps.sidetone_level_max > 0)
            .then(|| self.byte(SIDETONE_LEVEL_GET).ok().and_then(sidetone_level))
            .flatten();
        Ok(Status {
            battery,
            charging,
            mic_muted,
            sidetone,
            sidetone_level: level,
            voice_prompts: self.read_switch(VOICE_PROMPTS_GET).ok(),
            auto_off: self.auto_off.get(|| Some(self.read_auto_off())).flatten(),
            ..Status::default()
        })
    }

    fn set_sidetone(&self, on: bool) -> Res<bool> {
        self.set_byte(SIDETONE_GET, SIDETONE_SET, u8::from(on))
    }

    fn set_sidetone_level(&self, level: u8) -> Res<()> {
        let byte = sidetone_byte(level)
            .filter(|_| self.model.caps.sidetone_level_max > 0)
            .ok_or(HidError("unsupported"))?;
        self.set_byte(SIDETONE_LEVEL_GET, SIDETONE_LEVEL_SET, byte)?;
        Ok(())
    }

    fn set_auto_off(&self, minutes: u8) -> Res<()> {
        if !AUTO_OFF.contains(&minutes) {
            return Err(HidError("unsupported"));
        }
        if !self.connected()? {
            return Ok(());
        }
        if self.read_auto_off() == Some(minutes) {
            self.auto_off.set(Some(minutes));
        } else {
            self.write(AUTO_OFF_SET, &(u16::from(minutes) * 60).to_be_bytes())?;
            self.auto_off.clear();
        }
        Ok(())
    }

    fn set_voice_prompts(&self, on: bool) -> Res<()> {
        self.set_byte(VOICE_PROMPTS_GET, VOICE_PROMPTS_SET, u8::from(on))?;
        Ok(())
    }

    fn eq(&self, bands: &[Band]) -> Res<bool> {
        if bands.len() != GRID.len()
            || bands
                .iter()
                .any(|b| !(-FIXED_GAIN_LIMIT..=FIXED_GAIN_LIMIT).contains(&b.1))
        {
            return Err(HidError("unsupported EQ curve"));
        }
        if !self.connected()? {
            return Ok(false);
        }
        let _lock = self.link.lock()?;
        for (index, &(_, gain, _, _)) in bands.iter().enumerate() {
            self.send(SET, EQ_BAND_SET, &eq_args(index, gain))?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_encodes_signed_hundredths_and_applies_on_the_last_band() {
        assert_eq!(eq_args(0, -2.5), [0, 0xFF, 0x06, 0]);
        assert_eq!(eq_args(GRID.len() - 1, 6.0), [9, 0x02, 0x58, 1]);
    }

    #[test]
    fn sidetone_slider_round_trips_signed_gains() {
        for level in 0..=SIDETONE_LEVEL_MAX {
            assert_eq!(sidetone_byte(level).and_then(sidetone_level), Some(level));
        }
        assert_eq!(sidetone_byte(0), Some(0xFA));
        assert_eq!(sidetone_byte(5), Some(0xFF));
        assert_eq!(sidetone_byte(6), Some(0));
        assert_eq!(sidetone_byte(12), Some(6));
        assert_eq!(sidetone_byte(13), None);
        assert_eq!(sidetone_level(0xF9), None);
        assert_eq!(sidetone_level(7), None);
    }
}
