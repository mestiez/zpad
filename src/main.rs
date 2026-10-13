mod chunk;
mod dda;

use crate::chunk::Chunk;
use crate::dda::DDA;
use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use raylib::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fmt::{Debug, Display};
use std::fs;
use std::io::{Error, ErrorKind, Read, Write};
use std::path::Path;

const MAIN_COLOR: u32 = 0x96_00_FF_FF;
const CHUNK_RESOLUTION: usize = 128;
const COMPONENTS_PER_PIXEL: usize = 1;
const CHUNK_SIZE: i32 = CHUNK_RESOLUTION as i32 * SCALE;
const BUFFER_SIZE: usize = COMPONENTS_PER_PIXEL * CHUNK_RESOLUTION * CHUNK_RESOLUTION;
const SCALE: i32 = 4;
const GRID_INTERVAL: i32 = 32;

const MAGIC: &[u8] = &[8u8, 3u8, 9u8, 2u8];

fn main() {
    let (mut rl, thread) = init()
        .size(1024, 1024)
        .title(env!("CARGO_PKG_NAME"))
        .undecorated()
        .resizable()
        .build();

    let session_history_dir = {
        // we try to find a directory that can store the session history
        // TODO this is kind of fucked up and unreadable

        if let Ok(folder) = std::env::var("ZPAD_HISTORY_DIR") {
            folder
        } else if let Ok(home) = std::env::var("HOME") {
            let config = format!("{}/{}", home, ".config");
            let dst = format!("{}/{}/zpad", home, ".config");
            if let Ok(true) = fs::exists(config) {
                dst
            } else {
                "./session_history".into()
            }
        } else {
            "./session_history".into()
        }
    };
    let enable_history = fs::exists(session_history_dir.clone()).is_ok()
        || fs::create_dir_all(&session_history_dir).is_ok();
    let history = if enable_history {
        let mut h = Vec::new();
        for entry in fs::read_dir(session_history_dir.clone())
            .map(|f| f.collect())
            .unwrap_or(Vec::new())
        {
            if let Ok(entry) = entry
                && entry.path().ends_with(".pad")
            {
                h.push(entry.path());
            }
        }
        h.sort();
        h
    } else {
        Vec::new()
    };

    let mut history_index = Some(0usize);

    let session_id = format!("{:x}", std::time::UNIX_EPOCH.elapsed().unwrap().as_millis());
    let session_file = format!("{}/{}.pad", session_history_dir, session_id);

    let mut pan = Vector2::new(0.0, 0.0);
    let mut last_m_x: i32 = -1;
    let mut last_m_y: i32 = -1;
    let mut has_last_pos = false;

    let mut grid_opacity = 0.0;

    let mut chunks: HashMap<(i32, i32), Chunk> = HashMap::new();
    let mut chunks_to_update: HashSet<(i32, i32)> = HashSet::new();

    while !rl.window_should_close() {
        if rl.is_key_down(KeyboardKey::KEY_Q) {
            break;
        }

        let do_snap = rl.is_key_down(KeyboardKey::KEY_G);

        let t = rl.get_time() as f32;
        let dt = rl.get_frame_time();
        let w = rl.get_render_width();
        let h = rl.get_render_height();

        let m_x = rl.get_mouse_x();
        let m_y = rl.get_mouse_y();

        let left = rl.is_mouse_button_down(MouseButton::MOUSE_BUTTON_LEFT);
        let right = rl.is_mouse_button_down(MouseButton::MOUSE_BUTTON_RIGHT);

        let c_snap = |x: i32| -> i32 {
            if do_snap {
                snap_round(x, GRID_INTERVAL)
            } else {
                x
            }
        };

        if rl.is_key_pressed(KeyboardKey::KEY_F) {
            rl.toggle_fullscreen();
        }

        if enable_history {
            if rl.is_mouse_button_released(MouseButton::MOUSE_BUTTON_LEFT) {
                save(chunks.values(), chunks.len() as u32, &session_file);
            }
            if history.len() > 0 {
                if rl.is_key_pressed(KeyboardKey::KEY_LEFT) {
                    save(chunks.values(), chunks.len() as u32, &session_file);
                    let mut next_index = history_index.map(|f| f - 1).unwrap_or(0usize) as i32;
                    if next_index < 0 {
                        next_index = history.len() as i32 - 1;
                    }

                    if let Some(val) = history.get(next_index as usize) && let Some(str) = val.to_str() {
                        load(&mut rl, &thread, &mut chunks, str).ok();
                    }
                }
            }
        }

        if rl.is_mouse_button_down(MouseButton::MOUSE_BUTTON_MIDDLE) {
            if has_last_pos {
                pan.x += (m_x - last_m_x) as f32;
                pan.y += (m_y - last_m_y) as f32;
            }

            last_m_x = m_x;
            last_m_y = m_y;
            has_last_pos = true;
        } else if left || right {
            let value = if left { u8::MAX } else { 0 };

            chunks_to_update.insert(put_pixel_global(
                &mut rl,
                &thread,
                &mut chunks,
                c_snap(m_x - pan.x as i32),
                c_snap(m_y - pan.y as i32),
                value,
            ));

            if has_last_pos {
                let dda = DDA::new(
                    c_snap(last_m_x - pan.x as i32),
                    c_snap(last_m_y - pan.y as i32),
                    c_snap(m_x - pan.x as i32),
                    c_snap(m_y - pan.y as i32),
                );
                for position in dda {
                    chunks_to_update.insert(put_pixel_global(
                        &mut rl,
                        &thread,
                        &mut chunks,
                        position.0,
                        position.1,
                        value,
                    ));
                }
            }

            last_m_x = m_x;
            last_m_y = m_y;
            has_last_pos = true;

            for key in chunks_to_update.iter() {
                if let Some(chunk) = chunks.get_mut(&key) {
                    chunk.update_texture();
                }
            }
            chunks_to_update.clear();
        } else {
            has_last_pos = false;
        }

        let mut d = rl.begin_drawing(&thread);

        d.clear_background(Color::BLACK);
        for chunk in chunks.values_mut() {
            let screen_pos = Vector2::new(pan.x + chunk.x() as f32, pan.y + chunk.y() as f32);

            if let Some(texture) = &chunk.texture
                && screen_pos.x > -CHUNK_SIZE as f32
                && screen_pos.y > -CHUNK_SIZE as f32
                && screen_pos.x < w as f32
                && screen_pos.y < h as f32
            {
                d.draw_texture_ex(
                    texture,
                    screen_pos,
                    0.0,
                    SCALE as f32,
                    Color::get_color(MAIN_COLOR),
                );
            }
        }

        // draw grid points
        if do_snap {
            grid_opacity = lerp(grid_opacity, 0.8, 1.0 - 1e-5_f32.powf(dt));
        } else {
            grid_opacity *= 1e-1_f32.powf(dt);
        }

        if t < 2.0 || grid_opacity > 0.0 {
            let max_y = h / GRID_INTERVAL + 1;
            let t = (t - 0.4).max(0.0);

            if t > 0.0 {
                for x in 0..w / GRID_INTERVAL + 1 {
                    for y in 0..max_y {
                        let f = {
                            let mut fraction =
                                (y as f32 - t * h as f32 * 0.15) / max_y as f32 + 1.0;
                            if fraction > 1.0 {
                                fraction = 0.0;
                            }

                            fraction.clamp(0.0, 1.0).max(grid_opacity)
                        };
                        let c = Color::get_color(MAIN_COLOR).alpha(f);
                        d.draw_pixel(
                            ((x * GRID_INTERVAL) as f32 + (pan.x % GRID_INTERVAL as f32)) as i32,
                            ((y * GRID_INTERVAL) as f32 + (pan.y % GRID_INTERVAL as f32)) as i32,
                            c,
                        );
                    }
                }
            }
        }

        d.draw_rectangle_lines(0, 0, w, h, Color::get_color(MAIN_COLOR));
        if t < 1.0 {
            // we flash another one because it looks kind of cool
            let f = 1.0 - t;
            let c = Color::get_color(MAIN_COLOR).alpha(f);
            d.draw_rectangle_lines(16, 16, w - 32, h - 32, c);
            d.draw_rectangle(0, 0, w, h, c.alpha(f * f * f * f * 0.5));
        }
    }
}

fn put_pixel_global(
    rl: &mut RaylibHandle,
    thread: &RaylibThread,
    chunks: &mut HashMap<(i32, i32), Chunk>,
    x: i32,
    y: i32,
    value: u8,
) -> (i32, i32) {
    if let Some(chunk) = get_chunk_at(rl, &thread, chunks, x, y) {
        let pos = (chunk.x(), chunk.y());
        put_pixel(chunk.get_buffer_mut(), x - pos.0, y - pos.1, value);
        return (chunk.c_x, chunk.c_y);
    }

    (-1, -1)
}

fn put_pixel(buffer: &mut [u8], x: i32, y: i32, value: u8) {
    if x >= CHUNK_SIZE || y >= CHUNK_SIZE || x < 0 || y < 0 {
        return;
    }

    let index = canvas_to_index(x, y);
    for i in 0..COMPONENTS_PER_PIXEL {
        buffer[index + i] = value
    }
}

fn canvas_to_index(x: i32, y: i32) -> usize {
    ((x / SCALE + y / SCALE * (CHUNK_RESOLUTION as i32)) * COMPONENTS_PER_PIXEL as i32) as usize
}

fn get_chunk_at<'a>(
    rl: &mut RaylibHandle,
    thread: &RaylibThread,
    chunks: &'a mut HashMap<(i32, i32), Chunk>,
    x: i32,
    y: i32,
) -> Option<&'a mut Chunk> {
    let x = (x as f32).div_euclid(CHUNK_SIZE as f32) as i32;
    let y = (y as f32).div_euclid(CHUNK_SIZE as f32) as i32;
    let p = (x, y);

    if chunks.contains_key(&p) {
        return chunks.get_mut(&p);
    } else if let Some(created) = create_chunk(rl, thread, x, y) {
        chunks.insert(p, created);
        return get_chunk_at(rl, &thread, chunks, x, y);
    }

    None
}

fn create_chunk(rl: &mut RaylibHandle, thread: &RaylibThread, x: i32, y: i32) -> Option<Chunk> {
    let mut i = Image::gen_image_color(
        CHUNK_RESOLUTION as i32,
        CHUNK_RESOLUTION as i32,
        Color::BLACK,
    );
    i.set_format(PixelFormat::PIXELFORMAT_UNCOMPRESSED_GRAYSCALE);

    if let Ok(texture) = rl.load_texture_from_image(thread, &i) {
        return Some(Chunk {
            c_x: x,
            c_y: y,
            buffer: Box::new([0u8; BUFFER_SIZE]),
            texture: Some(texture),
        });
    }

    None
}

fn save<'a>(
    chunks: impl IntoIterator<Item = &'a Chunk>,
    chunks_len: u32,
    dst: impl AsRef<Path> + Display + Clone,
) {
    let buffer = Vec::new();
    let mut cursor = std::io::Cursor::new(buffer);

    if cursor.write(MAGIC).is_ok() && cursor.write_u32::<LittleEndian>(chunks_len).is_ok() {
        for chunk in chunks {
            if cursor.write_i32::<LittleEndian>(chunk.c_x).is_err()
                || cursor.write_i32::<LittleEndian>(chunk.c_y).is_err()
                || cursor.write(chunk.get_buffer()).is_err()
            {
                eprintln!("failed to save chunk");
                return;
            }
        }
    }

    if fs::write(dst.clone(), cursor.into_inner()).is_ok() {
        println!("saved to {}", dst.clone());
    }
}

fn load<'a>(
    rl: &mut RaylibHandle,
    thread: &RaylibThread,
    chunks: &'a mut HashMap<(i32, i32), Chunk>,
    src: impl AsRef<Path> + Display + Clone,
) -> Result<(), Error> {
    let mut output = Vec::new();
    if let Ok(file) = fs::read(src.clone()) {
        let mut cursor = std::io::Cursor::new(file);
        let mut magic_c = [0u8; MAGIC.len()];
        if cursor.read_exact(&mut magic_c).is_ok() && magic_c.iter().eq(MAGIC.iter()) {
            let len = cursor.read_u32::<LittleEndian>().unwrap_or(0);
            for _ in 0..len {
                let x = cursor.read_i32::<LittleEndian>().unwrap_or(0);
                let y = cursor.read_i32::<LittleEndian>().unwrap_or(0);
                let mut data = [0; BUFFER_SIZE];
                if let Ok(_) = cursor.read_exact(&mut data) {
                    output.push(Chunk {
                        buffer: data.into(),
                        c_y: y,
                        c_x: x,
                        texture: None,
                    });
                }
            }
        }
    }

    if !output.is_empty() {
        chunks.clear();
        for src in output {
            if let Some(mut target) = create_chunk(rl, thread, src.c_x, src.c_y) {
                target.get_buffer_mut().copy_from_slice(src.get_buffer());
                target.update_texture();
                chunks.insert((target.c_x, target.c_y), target);
            }
        }

        return Ok(());
    }

    Err(Error::new(ErrorKind::Other, "failed to load file"))
}

fn snap_round(value: i32, interval: i32) -> i32 {
    ((value as f32 / interval as f32).round() * interval as f32) as i32
}
