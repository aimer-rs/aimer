//! Linux: the event devices of the kernel, asked for their state.
//!
//! The kernel keeps what is held and where every axis is, so nothing has to be read event by event, and nothing
//! is lost when a game does not look for a while.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::evdev::{BTN_GAMEPAD, KEY_COUNT, Layout, axis, between};
use crate::{Gamepad, GamepadId};

const DEVICES: &str = "/dev/input";
/// How often it looks for new devices.
const SEARCH: Duration = Duration::from_millis(500);
/// How long it goes on trying after the last device came. The user is allowed to open it a moment later.
const PATIENCE: Duration = Duration::from_secs(3);

type Keys = [u8; KEY_COUNT / 8];

pub(crate) struct Backend {
    pads: Vec<Device>,
    next: u32,
    searched: Option<Instant>,
    /// When the folder last changed, and when that was seen.
    changed: Option<(SystemTime, Instant)>,
}

struct Device {
    id: GamepadId,
    path: PathBuf,
    file: File,
    layout: Layout,
    /// The number of the rumble the kernel keeps for it, or -1 before the first. `None` when it cannot shake.
    rumble: Option<i16>,
}

/// `struct input_absinfo`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

/// `struct ff_effect` with an `ff_rumble_effect` in its union, whose largest member is `ff_periodic_effect`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Effect {
    kind: u16,
    id: i16,
    direction: u16,
    trigger: [u16; 2],
    length: u16,
    delay: u16,
    union: EffectUnion,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct EffectUnion {
    strong: u16,
    weak: u16,
    rest: [u16; 7],
    rest_len: u32,
    rest_data: usize,
}

// As the kernel has it, for its size is a part of the request.
const _: () = assert!(size_of::<Effect>() == if size_of::<usize>() == 8 { 48 } else { 44 });

const EV_FF: u16 = 0x15;
const FF_RUMBLE: u16 = 0x50;
/// The request that gives the kernel an effect: `EVIOCSFF`.
const KEEP_EFFECT: u32 = 1 << 30 | (size_of::<Effect>() as u32) << 16 | (b'E' as u32) << 8 | 0x80;

/// Asks a device to fill `answer`, by the number of a request of `linux/input.h` that reads.
///
/// `T` has to be plain numbers, for which any bytes are valid.
fn ask<T: Copy>(file: &File, number: u32, answer: &mut T) -> bool {
    let request = 2 << 30 | (size_of::<T>() as u32) << 16 | u32::from(b'E') << 8 | number;
    // SAFETY: the request says how long `answer` is, so the kernel writes no more than fits into it.
    unsafe { libc::ioctl(file.as_raw_fd(), request as _, std::ptr::from_mut(answer)) >= 0 }
}

fn has(bits: &[u8], index: u16) -> bool {
    bits.get(usize::from(index) / 8)
        .is_some_and(|byte| byte & 1 << (index % 8) != 0)
}

impl Device {
    /// `None` when it is no gamepad or may not be opened.
    fn open(id: GamepadId, path: &Path) -> Option<Self> {
        let open = |write| {
            OpenOptions::new()
                .read(true)
                .write(write)
                .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(path)
        };
        // Only who may write can shake it.
        let (file, writable) = match open(true) {
            Ok(file) => (file, true),
            Err(_) => (open(false).ok()?, false),
        };
        let mut keys: Keys = [0; KEY_COUNT / 8];
        if !ask(&file, 0x20 + 1, &mut keys) || !has(&keys, BTN_GAMEPAD) {
            return None;
        }
        let mut axes = [0_u8; axis::COUNT.div_ceil(8)];
        ask(&file, 0x20 + 3, &mut axes);
        // The bus, the vendor, the product and the version.
        let mut identity = [0_u16; 4];
        ask(&file, 0x02, &mut identity);
        let mut name = [0_u8; 128];
        ask(&file, 0x06, &mut name);
        let layout = Layout::new(|code| has(&axes, code), identity[1], &String::from_utf8_lossy(&name));
        let mut effects = [0_u8; 16];
        let shakes = writable && ask(&file, 0x20 + u32::from(EV_FF), &mut effects) && has(&effects, FF_RUMBLE);
        Some(Self {
            id,
            path: path.to_owned(),
            file,
            layout,
            rumble: shakes.then_some(-1),
        })
    }

    /// It fails when the gamepad was unplugged, which the next look finds out.
    fn shake(&mut self, strength: [f32; 2], duration: Duration) {
        let Some(id) = self.rumble else { return };
        let starts = !duration.is_zero();
        if starts {
            let [strong, weak] = strength.map(|part| (part * f32::from(u16::MAX)) as u16);
            let mut effect = Effect {
                kind: FF_RUMBLE,
                id,
                // Zero would be without an end.
                length: duration.as_millis().clamp(1, 0x7fff) as u16,
                union: EffectUnion {
                    strong,
                    weak,
                    ..Default::default()
                },
                ..Default::default()
            };
            // SAFETY: the request says how long `effect` is. The kernel reads it, and writes the number of a new
            // effect into it.
            let kept = unsafe { libc::ioctl(self.file.as_raw_fd(), KEEP_EFFECT as _, &raw mut effect) >= 0 };
            if !kept {
                return;
            }
            self.rumble = Some(effect.id);
        } else if id < 0 {
            return;
        }
        // SAFETY: an `input_event` is plain numbers, for which zeros are valid.
        let mut event: libc::input_event = unsafe { std::mem::zeroed() };
        event.type_ = EV_FF;
        event.code = self.rumble.map_or(0, |id| id as u16);
        event.value = i32::from(starts);
        // SAFETY: the bytes are those of `event`, all of which were written above, and it outlives them.
        let bytes = unsafe { std::slice::from_raw_parts((&raw const event).cast::<u8>(), size_of_val(&event)) };
        let _ = self.file.write(bytes);
    }

    /// `None` when it was unplugged.
    fn read(&self) -> Option<Gamepad> {
        let mut keys: Keys = [0; KEY_COUNT / 8];
        if !ask(&self.file, 0x18, &mut keys) {
            return None;
        }
        let mut axes = [None; axis::COUNT];
        for code in self.layout.axes() {
            let mut info = AbsInfo::default();
            if ask(&self.file, 0x40 + u32::from(code), &mut info) {
                axes[usize::from(code)] = between(info.value, info.minimum, info.maximum);
            }
        }
        Some(self.layout.read(self.id, |code| has(&keys, code), |code| axes[usize::from(code)]))
    }
}

impl Backend {
    pub(crate) fn new() -> Self {
        Self {
            pads: Vec::new(),
            next: 1,
            searched: None,
            changed: None,
        }
    }

    pub(crate) fn poll(&mut self, found: &mut Vec<Gamepad>) {
        if self.searched.is_none_or(|at| at.elapsed() >= SEARCH) {
            self.searched = Some(Instant::now());
            self.search();
        }
        self.pads.retain(|device| match device.read() {
            Some(pad) => {
                found.push(pad);
                true
            }
            None => false,
        });
    }

    pub(crate) fn rumble(&mut self, id: GamepadId, strength: [f32; 2], duration: Duration) {
        if let Some(device) = self.pads.iter_mut().find(|device| device.id == id) {
            device.shake(strength, duration);
        }
    }

    fn search(&mut self) {
        let Ok(changed) = std::fs::metadata(DEVICES).and_then(|folder| folder.modified()) else {
            return;
        };
        match self.changed {
            Some((at, seen)) if at == changed => {
                if seen.elapsed() > PATIENCE {
                    return;
                }
            }
            _ => self.changed = Some((changed, Instant::now())),
        }
        let Ok(devices) = std::fs::read_dir(DEVICES) else {
            return;
        };
        for path in devices.flatten().map(|entry| entry.path()) {
            let is_event = path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("event"));
            if !is_event || self.pads.iter().any(|device| device.path == path) {
                continue;
            }
            if let Some(device) = Device::open(GamepadId(self.next), &path) {
                self.next += 1;
                self.pads.push(device);
            }
        }
    }
}
