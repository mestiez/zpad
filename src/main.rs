mod chunk;
mod dda;

use crate::chunk::Chunk;
use crate::dda::DDA;
use binary_rw::{BinaryReader, Endian, FileStream};
use raylib::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs::{DirEntry, File};
use std::io::{BufRead, BufWriter, Error, ErrorKind, Read, Write};
use std::ops::Deref;
use std::path::Path;
use std::{fs, range};

const MAIN_COLOR: u32 = 0x96_00_FF_FF;
const CHUNK_RESOLUTION: usize = 128;
const COMPONENTS_PER_PIXEL: usize = 1;
const CHUNK_SIZE: i32 = CHUNK_RESOLUTION as i32 * SCALE;
const BUFFER_SIZE: usize = COMPONENTS_PER_PIXEL * CHUNK_RESOLUTION * CHUNK_RESOLUTION;
const SCALE: i32 = 4;
const GRID_INTERVAL: i32 = 32;

fn main() {
    let (mut rl, thread) = init()
        .size(1024, 1024)
        .title(env!("CARGO_PKG_NAME"))
        .undecorated()
        .resizable()
        .build();

    // let mut canvas_id = std::time::SystemTime::now()
    //     .duration_since(std::time::UNIX_EPOCH)
    //     .unwrap()
    //     .as_secs();
    // let cache_dir = dirs::cache_dir().unwrap().join(env!("CARGO_PKG_NAME"));
    // let get_canvas_path = |canvas_id| cache_dir.join(format!("{:?}", canvas_id));
    // let can_read_write = cache_dir.exists() || fs::create_dir_all(&cache_dir).is_ok();

    let mut pan = Vector2::new(0.0, 0.0);
    let mut last_m_x: i32 = -1;
    let mut last_m_y: i32 = -1;
    let mut brush_size: f32 = 1.0;
    let mut has_last_m = false;
    let mut should_save = false;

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

        let wheel = rl.get_mouse_wheel_move();
        if wheel.abs() > 0.0 {
            brush_size = (brush_size + wheel).clamp(1.0, 16.0);
        }

        if rl.is_mouse_button_down(MouseButton::MOUSE_BUTTON_MIDDLE) {
            if has_last_m {
                pan.x += (m_x - last_m_x) as f32;
                pan.y += (m_y - last_m_y) as f32;
            }

            last_m_x = m_x;
            last_m_y = m_y;
            has_last_m = true;
        } else if left || right {
            let value = if left { u8::MAX } else { 0 };

            brush_global(
                &mut rl,
                &thread,
                &mut chunks,
                c_snap(m_x - pan.x as i32),
                c_snap(m_y - pan.y as i32),
                value,
                brush_size,
                &mut chunks_to_update,
            );

            if has_last_m {
                let dda = DDA::new(
                    c_snap(last_m_x - pan.x as i32),
                    c_snap(last_m_y - pan.y as i32),
                    c_snap(m_x - pan.x as i32),
                    c_snap(m_y - pan.y as i32),
                );
                for position in dda {
                    brush_global(
                        &mut rl,
                        &thread,
                        &mut chunks,
                        position.0,
                        position.1,
                        value,
                        brush_size,
                        &mut chunks_to_update,
                    )
                }
            }

            last_m_x = m_x;
            last_m_y = m_y;
            has_last_m = true;

            for key in chunks_to_update.iter() {
                if let Some(chunk) = chunks.get_mut(&key) {
                    chunk.update_texture();
                }
                should_save = true;
            }
            chunks_to_update.clear();
        } else {
            has_last_m = false;
        }

        // if should_save
        //     && (rl.is_mouse_button_released(MouseButton::MOUSE_BUTTON_LEFT)
        //         || rl.is_mouse_button_released(MouseButton::MOUSE_BUTTON_RIGHT))
        // {
        //     should_save = false;
        //
        //     let canvas_path = get_canvas_path(canvas_id.to_owned());
        //     match save(&canvas_id, &chunks, &canvas_path) {
        //         Ok(_) => println!("Saved chunks to {:?}", canvas_path),
        //         Err(_) => eprintln!("Can't save chunks to {:?}", canvas_path),
        //     }
        // }

        let mut d = rl.begin_drawing(&thread);

        d.clear_background(Color::BLACK);
        for chunk in chunks.values_mut() {
            let screen_pos = Vector2::new(pan.x + chunk.x() as f32, pan.y + chunk.y() as f32);

            if screen_pos.x > -CHUNK_SIZE as f32
                && screen_pos.y > -CHUNK_SIZE as f32
                && screen_pos.x < w as f32
                && screen_pos.y < h as f32
            {
                d.draw_texture_ex(
                    &chunk.texture,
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

fn save(id: &u64, chunks: &HashMap<(i32, i32), Chunk>, path: &Path) -> std::io::Result<()> {
    let mut dst = BufWriter::new(File::create(path)?);
    dst.write_all(b"zps")?;
    dst.write_all(&BUFFER_SIZE.to_le_bytes())?; // usize  | buffer size
    dst.write_all(&id.to_le_bytes())?; // u64    | canvas id
    dst.write_all(&chunks.len().to_le_bytes())?; // usize | count
    for chunk in chunks.values() {
        dst.write_all(&chunk.c_x.to_le_bytes())?; // i32  | c_x
        dst.write_all(&chunk.c_y.to_le_bytes())?; // i32  | c_y
        dst.write_all(chunk.buffer.deref())?; // i32 c_y
    }
    dst.write_all(&[b'\0'])?;
    Ok(())
}

fn load(
    rl: &mut RaylibHandle,
    thread: &RaylibThread,
    chunks: &mut HashMap<(i32, i32), Chunk>,
    path: &Path,
) -> std::io::Result<u64> {
    let file = FileStream::open(path);
    if let Ok(mut stream) = file {
        chunks.clear();
        let mut reader = BinaryReader::new(&mut stream, Endian::Little);

        if !reader.read_bytes(3).is_ok_and(|f| f.eq(b"zps")) {
            return Err(Error::new(ErrorKind::Other, "invalid magic sequence"));
        }

        if !reader.read_usize().is_ok_and(|f| f == BUFFER_SIZE) {
            return Err(Error::new(ErrorKind::Other, "buffer size does not match"));
        }

        let id = reader.read_u64().unwrap();
        let chunk_count = reader.read_usize().unwrap();

        for i in 0..chunk_count {
            let c_x = reader.read_i32().unwrap();
            let c_y = reader.read_i32().unwrap();
            if let Ok(buffer) = reader.read_bytes(BUFFER_SIZE)
                && let Some(mut chunk) = create_chunk(rl, thread, c_x, c_y)
            {
                chunk.buffer.copy_from_slice(buffer.as_slice());
                chunks.insert((c_x, c_y), chunk);
            }
        }

        return Ok(id);
    }

    Err(Error::new(ErrorKind::Other, "somehow failed to read"))
}

fn brush_global(
    rl: &mut RaylibHandle,
    thread: &RaylibThread,
    chunks: &mut HashMap<(i32, i32), Chunk>,
    x: i32,
    y: i32,
    value: u8,
    brush_size: f32,
    update_queue: &mut HashSet<(i32, i32)>,
) {
    let b_c = brush_size.abs().floor() as i32;
    let center = Vector2::new(x as f32, y as f32);
    let brush_size_sqrd = brush_size * brush_size;

    for i_x in -b_c..b_c {
        for i_y in -b_c..b_c {
            let p = Vector2::new((x + i_x) as f32, (y + i_y) as f32);

            if (p.distance_sqr(center) < brush_size_sqrd) {
                update_queue.insert(put_pixel_global(
                    rl,
                    thread,
                    chunks,
                    x + i_x,
                    y + i_y,
                    value,
                ));
            }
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
    let c_x = (x as f32).div_euclid(CHUNK_SIZE as f32) as i32;
    let c_y = (y as f32).div_euclid(CHUNK_SIZE as f32) as i32;
    let p = (c_x, c_y);

    if chunks.contains_key(&p) {
        return chunks.get_mut(&p);
    } else if let Some(chunk) = create_chunk(rl, thread, c_x, c_y) {
        chunks.insert(p, chunk);
    }

    None
}

fn create_chunk(rl: &mut RaylibHandle, thread: &RaylibThread, c_x: i32, c_y: i32) -> Option<Chunk> {
    let mut i = Image::gen_image_color(
        CHUNK_RESOLUTION as i32,
        CHUNK_RESOLUTION as i32,
        Color::BLACK,
    );
    i.set_format(PixelFormat::PIXELFORMAT_UNCOMPRESSED_GRAYSCALE);

    if let Ok(texture) = rl.load_texture_from_image(thread, &i) {
        return Some(Chunk {
            c_x,
            c_y,
            buffer: Box::new([0u8; BUFFER_SIZE]),
            texture,
        });
    }

    None
}

fn snap_round(value: i32, interval: i32) -> i32 {
    ((value as f32 / interval as f32).round() * interval as f32) as i32
}
