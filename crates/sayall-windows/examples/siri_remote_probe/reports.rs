#[derive(Default)]
pub(super) struct Reports {
    pub button_reports: usize,
    pub down_edges: u32,
    pub up_edges: u32,
    pub siri_down: usize,
    pub siri_up: usize,
    pub one_contact: usize,
    pub two_contacts: usize,
    pub touch_moves: usize,
    pub touch_releases: usize,
    pub audio_frames: usize,
    pub audio_gaps: u64,
    pub audio_duplicates: usize,
    pub audio_out_of_order: usize,
    pub audio_end: usize,
    pub malformed: usize,
    pub unknown: usize,
    buttons: u16,
    contacts: [Option<u32>; 2],
    audio_seq: Option<u16>,
}

impl Reports {
    pub fn observe(&mut self, report: &[u8]) {
        let accepted = match report.split_first() {
            Some((&0xfb, payload)) => self.observe_buttons(payload),
            Some((&0xfc, payload)) => self.observe_touch(payload),
            Some((&0xfa, payload)) => self.observe_audio(payload),
            Some(_) => {
                self.unknown += 1;
                true
            }
            None => false,
        };
        self.malformed += usize::from(!accepted);
    }

    fn observe_buttons(&mut self, payload: &[u8]) -> bool {
        const SIRI: u16 = 0x20;
        let Some(bytes) = unpad(payload, 2) else {
            return false;
        };
        let buttons = u16::from_le_bytes([bytes[0], bytes[1]]) & 0x1fff;
        let down = buttons & !self.buttons;
        let up = self.buttons & !buttons;
        self.button_reports += 1;
        self.down_edges += down.count_ones();
        self.up_edges += up.count_ones();
        self.siri_down += usize::from(down & SIRI != 0);
        self.siri_up += usize::from(up & SIRI != 0);
        if (down | up) & SIRI != 0 {
            self.audio_seq = None;
        }
        self.buttons = buttons;
        true
    }

    fn observe_touch(&mut self, payload: &[u8]) -> bool {
        let Some(bytes) = unpad(payload, 18).or_else(|| unpad(payload, 11)) else {
            return false;
        };
        if bytes[0] != 0x32 {
            return false;
        }
        let mut contacts = [None; 2];
        for (next, slot) in contacts.iter_mut().zip(bytes[4..].chunks_exact(7)) {
            if slot[3..6].iter().any(|&byte| byte != 0) {
                *next = Some(u32::from_le_bytes([slot[0], slot[1], slot[2], 0]));
            }
        }
        self.touch_moves += usize::from(
            self.contacts
                .iter()
                .zip(contacts)
                .any(|(previous, next)| previous.is_some() && next.is_some() && *previous != next),
        );
        self.touch_releases += self
            .contacts
            .iter()
            .zip(contacts)
            .filter(|(previous, next)| previous.is_some() && next.is_none())
            .count();
        self.contacts = contacts;
        match self.active_contacts() {
            1 => self.one_contact += 1,
            2 => self.two_contacts += 1,
            _ => {}
        }
        true
    }

    fn observe_audio(&mut self, payload: &[u8]) -> bool {
        let Some(bytes) = unpad(payload, 99) else {
            return false;
        };
        if bytes.iter().all(|&byte| byte == 0) {
            self.audio_seq = None;
            self.audio_end += 1;
            return true;
        }
        let declared_len = usize::from(bytes[4]);
        if !(2..=94).contains(&declared_len) || bytes[5] != 0xb8 {
            return false;
        }
        self.audio_frames += 1;
        let seq = u16::from_le_bytes([bytes[2], bytes[3]]);
        if let Some(previous) = self.audio_seq {
            match seq.wrapping_sub(previous) {
                0 => {
                    self.audio_duplicates += 1;
                    return true;
                }
                step @ 1..=0x7fff => self.audio_gaps += u64::from(step - 1),
                _ => {
                    self.audio_out_of_order += 1;
                    return true;
                }
            }
        }
        self.audio_seq = Some(seq);
        true
    }

    pub fn held_buttons(&self) -> u32 {
        self.buttons.count_ones()
    }

    pub fn active_contacts(&self) -> usize {
        self.contacts.iter().flatten().count()
    }
}

// Windows can deliver fixed-width HID reports. Accept zero padding after the
// reference payload, and preserve the actual length separately in the probe.
fn unpad(bytes: &[u8], len: usize) -> Option<&[u8]> {
    let (body, padding) = bytes.split_at_checked(len)?;
    padding.iter().all(|&byte| byte == 0).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(first: Option<u8>, second: Option<u8>) -> [u8; 19] {
        let mut frame = [0; 19];
        frame[0] = 0xfc;
        frame[1] = 0x32;
        for (start, x) in [(5, first), (12, second)] {
            if let Some(x) = x {
                frame[start] = x;
                frame[start + 3] = 1;
            }
        }
        frame
    }

    fn audio(seq: u16) -> [u8; 100] {
        let mut frame = [0; 100];
        frame[0] = 0xfa;
        frame[3..5].copy_from_slice(&seq.to_le_bytes());
        frame[5] = 4;
        frame[6] = 0xb8; // Synthetic framing only; this is not a decodable Opus fixture.
        frame
    }

    #[test]
    fn counts_edges_and_holds_without_counting_duplicate_snapshots() {
        let mut stats = Reports::default();
        for report in [[0xfb, 0x28, 0], [0xfb, 0x28, 0], [0xfb, 0x20, 0]] {
            stats.observe(&report);
        }
        assert_eq!(
            (stats.down_edges, stats.up_edges, stats.held_buttons()),
            (2, 1, 1)
        );
        stats.observe(&[0xfb, 0, 0, 0, 0]);
        assert_eq!(
            (stats.siri_down, stats.siri_up, stats.held_buttons()),
            (1, 1, 0)
        );
        assert_eq!(stats.button_reports, 4);
    }

    #[test]
    fn distinguishes_motion_second_contact_and_lift_off() {
        let mut stats = Reports::default();
        stats.observe(&touch(Some(3), None)[..12]);
        stats.observe(&touch(Some(4), Some(6)));
        stats.observe(&touch(None, Some(7)));
        assert_eq!(stats.active_contacts(), 1);
        stats.observe(&touch(None, None));
        assert_eq!(
            (stats.one_contact, stats.two_contacts, stats.touch_moves),
            (2, 1, 2)
        );
        assert_eq!((stats.touch_releases, stats.active_contacts()), (2, 0));
    }

    #[test]
    fn counts_only_structurally_complete_audio_and_resets_sequence_per_hold() {
        let mut stats = Reports::default();
        for seq in [u16::MAX, 0, 0, 2, 1, 3] {
            stats.observe(&audio(seq));
        }
        stats.observe(&audio(4)[..8]);
        let mut end = [0; 100];
        end[0] = 0xfa;
        stats.observe(&end);
        stats.observe(&audio(1234));
        stats.observe(&[0xfb, 0x20, 0]);
        stats.observe(&[0xfb, 0, 0]);
        stats.observe(&audio(4321));
        assert_eq!((stats.audio_frames, stats.audio_gaps), (8, 1));
        assert_eq!((stats.audio_duplicates, stats.audio_out_of_order), (1, 1));
        assert_eq!((stats.audio_end, stats.malformed), (1, 1));
    }

    #[test]
    fn rejects_short_or_unrecognized_payloads() {
        let mut stats = Reports::default();
        stats.observe(&[]);
        stats.observe(&[0xfb, 0]);
        stats.observe(&[0xfc, 0]);
        stats.observe(&[0x42, 0, 0]);
        assert_eq!((stats.malformed, stats.unknown), (3, 1));
    }
}
