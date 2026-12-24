use std::cell::RefCell;
use std::ops::Range;

use fold::{Picture, Value};

struct Slot {
    picture: Picture,
    gpu: Option<fold::GpuProgram>,
    rgba: Vec<u8>,
    packed: Vec<u8>,
    rows: Range<usize>,
}

#[test]
fn changed_regions_keep_straight_rgba() {
    let mut slot = Slot {
        gpu: None,
        picture: fold::load("~fold v1 1x1\ndraw #ff8000 * TIME").unwrap(),
        rgba: Vec::new(),
        packed: Vec::new(),
        rows: 0..1,
    };
    slot.pack(0.5);
    assert_eq!(slot.rgba.capacity(), 0);
    assert_eq!(&slot.packed[16..], &[255, 128, 0, 128]);
    slot.update(0.5);
    assert_eq!(slot.rgba, [255, 128, 0, 128]);
    slot.pack(0.0);
    slot.update(0.0);
    assert_eq!(slot.rgba, [0; 4]);
}

#[test]
fn partial_last_band_keeps_global_coordinates() {
    let mut slot = Slot {
        gpu: None,
        picture: fold::load("~fold v1 3x18\ndraw #ff8000 * TIME").unwrap(),
        rgba: Vec::new(),
        packed: Vec::new(),
        rows: 16..18,
    };
    slot.picture.band(slot.rows.clone());
    slot.pack(0.5);
    let header: Vec<_> = [0u32, 16, 3, 2]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    assert_eq!(&slot.packed[..16], header);
    assert_eq!(&slot.packed[16..], [255, 128, 0, 128].repeat(6));
    slot.pack(0.5);
    assert!(slot.packed.is_empty());
    slot.pack(0.0);
    assert_eq!(&slot.packed[16..], &[0; 24]);
    assert_eq!(slot.rgba.capacity(), 0);
}

fn write_rgba(pixels: &[u32], bytes: &mut [u8]) {
    for (rgba, pixel) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
        let [a, r, g, b] = pixel.to_be_bytes();
        *rgba = [r, g, b, a];
    }
}

impl Slot {
    fn update(&mut self, time: f32) {
        self.picture.frame(time);
        let width = self.picture.width();
        let pixels = self.picture.pixels();
        // A previous changes() call may have consumed all the dirty rectangles.
        if self.rgba.is_empty() {
            self.rgba.resize(pixels.len() * 4, 0);
            write_rgba(pixels, &mut self.rgba);
            return;
        }
        for area in self.picture.changed() {
            for row in area.top..area.top + area.height {
                let start = row * width + area.left;
                let end = start + area.width;
                write_rgba(&pixels[start..end], &mut self.rgba[start * 4..end * 4]);
            }
        }
    }

    fn pack(&mut self, time: f32) {
        self.picture.frame(time);
        // Workers send changed regions directly, without a second full canvas.
        self.rgba.clear();
        let width = self.picture.width();
        let pixels = self.picture.pixels();
        self.packed.clear();
        for area in self.picture.changed() {
            for number in [area.left, area.top, area.width, area.height] {
                self.packed.extend((number as u32).to_le_bytes());
            }
            for row in area.top..area.top + area.height {
                let start = row * width + area.left;
                let offset = self.packed.len();
                self.packed.resize(offset + area.width * 4, 0);
                write_rgba(
                    &pixels[start..start + area.width],
                    &mut self.packed[offset..],
                );
            }
        }
    }
}

thread_local! {
    static INBOX: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static MESSAGE: RefCell<String> = const { RefCell::new(String::new()) };
    static SLOTS: RefCell<Vec<Option<Slot>>> = const { RefCell::new(Vec::new()) };
}

fn with_slot<T>(id: usize, act: impl FnOnce(&mut Slot) -> T) -> Option<T> {
    SLOTS.with_borrow_mut(|slots| slots.get_mut(id)?.as_mut().map(act))
}

#[unsafe(no_mangle)]
pub extern "C" fn inbox(length: usize) -> *mut u8 {
    INBOX.with_borrow_mut(|inbox| {
        inbox.clear();
        inbox.resize(length, 0);
        inbox.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn load() -> i32 {
    let limits = fold::Limits::default();
    load_with_limits(limits.render_bytes, limits.compile_work)
}

#[unsafe(no_mangle)]
pub extern "C" fn load_with_limits(render_bytes: usize, compile_work: usize) -> i32 {
    let limits = fold::Limits {
        render_bytes,
        compile_work,
    };
    let loaded = INBOX.with_borrow(|inbox| match std::str::from_utf8(inbox) {
        Ok(source) => fold::load_with_limits(source, limits),
        Err(_) => Err("the file is not valid UTF-8".into()),
    });
    match loaded {
        Ok(picture) => {
            let rows = 0..picture.height();
            SLOTS.with_borrow_mut(|slots| {
                slots.push(Some(Slot {
                    picture,
                    gpu: None,
                    rgba: Vec::new(),
                    packed: Vec::new(),
                    rows,
                }));
                slots.len() as i32 - 1
            })
        }
        Err(message) => {
            MESSAGE.set(message);
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn message() -> *const u8 {
    MESSAGE.with_borrow(|message| message.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn message_length() -> usize {
    MESSAGE.with_borrow(|message| message.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn inputs(id: usize) -> usize {
    let line = |input: fold::Input| match input.default {
        Value::Num(n) => {
            let (lo, hi) = input.range.unwrap_or((n, n));
            format!("{}\tnum\t{lo}\t{hi}\t{n}", input.name)
        }
        Value::Colour([r, g, b, a]) => format!("{}\tcolour\t{r}\t{g}\t{b}\t{a}", input.name),
    };
    let lines = with_slot(id, |slot| {
        slot.picture.inputs().into_iter().map(line).collect()
    })
    .unwrap_or_else(Vec::new);
    MESSAGE.set(lines.join("\n"));
    lines.len()
}

fn set(id: usize, value: Value, seconds: f32) -> i32 {
    let name = INBOX.with_borrow(|inbox| String::from_utf8_lossy(inbox).into_owned());
    status(with_slot(id, |slot| {
        slot.picture.set_eased(&name, value, seconds)
    }))
}

fn status(result: Option<Result<(), String>>) -> i32 {
    match result {
        Some(Ok(())) => 0,
        Some(Err(message)) => {
            MESSAGE.set(message);
            -1
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn set_num(id: usize, value: f32, seconds: f32) -> i32 {
    set(id, Value::Num(value), seconds)
}

#[unsafe(no_mangle)]
pub extern "C" fn set_colour(id: usize, r: f32, g: f32, b: f32, a: f32, seconds: f32) -> i32 {
    set(id, Value::Colour([r, g, b, a]), seconds)
}

#[unsafe(no_mangle)]
pub extern "C" fn width(id: usize) -> usize {
    with_slot(id, |slot| slot.picture.width()).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn height(id: usize) -> usize {
    with_slot(id, |slot| slot.picture.height()).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn resize(id: usize, width: usize) -> i32 {
    status(with_slot(id, |slot| {
        slot.picture.resize(width)?;
        slot.rgba.clear();
        slot.rows = 0..slot.picture.height();
        Ok(())
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn zoom(id: usize, scale: f32, x: f32, y: f32) -> i32 {
    status(with_slot(id, |slot| slot.picture.zoom(scale, x, y)))
}

#[unsafe(no_mangle)]
pub extern "C" fn band(id: usize, top: usize, rows: usize) {
    with_slot(id, |slot| {
        let height = slot.picture.height();
        let top = top.min(height);
        slot.rows = top..top.saturating_add(rows).min(height);
        slot.picture.band(slot.rows.clone());
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn wgsl(id: usize) -> usize {
    with_slot(id, |slot| {
        let Some((program, source)) = slot.picture.gpu_program() else {
            return 0;
        };
        let len = program.byte_len();
        slot.gpu = Some(program);
        MESSAGE.set(source);
        len
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn probe(id: usize) -> *const u8 {
    with_slot(id, |slot| {
        let (params, pixels) = slot.gpu.as_mut()?.probe(&slot.picture)?;
        Some(INBOX.with_borrow_mut(|bytes| {
            bytes.clear();
            bytes.extend(params.iter().flat_map(|value| value.to_le_bytes()));
            bytes.extend(
                pixels
                    .iter()
                    .flat_map(|value| value.rotate_left(8).to_be_bytes()),
            );
            bytes.as_ptr()
        }))
    })
    .flatten()
    .unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub extern "C" fn parameters(id: usize, time: f32, display: bool) -> *const f32 {
    with_slot(id, |slot| {
        slot.gpu
            .as_mut()?
            .parameters(&mut slot.picture, time, display)
            .map(<[f32]>::as_ptr)
    })
    .flatten()
    .unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub extern "C" fn frame(id: usize, time: f32) -> *const u8 {
    with_slot(id, |slot| {
        slot.update(time);
        slot.rgba[slot.rows.start * slot.picture.width() * 4..].as_ptr()
    })
    .unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub extern "C" fn changes(id: usize, time: f32) -> usize {
    with_slot(id, |slot| {
        slot.pack(time);
        slot.packed.len()
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn packed(id: usize) -> *const u8 {
    with_slot(id, |slot| slot.packed.as_ptr()).unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub extern "C" fn unload(id: usize) {
    SLOTS.with_borrow_mut(|slots| {
        if let Some(slot) = slots.get_mut(id) {
            *slot = None;
        }
    });
}
