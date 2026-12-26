//! Парсер `.osm` — модели GSC, вариант Quake II MD2 (магия IDP2, версия 8).
//!
//! Отличия от стандартного MD2 (подтверждено по 3897 файлам Steam-копии):
//! - st: `num_st × 2×f32` (8 байт, не два i16); бывают значения > 1 (тайлинг);
//! - треугольник: `3×i32` индексов вершин + `3×i32` индексов st (24 байта, не u16);
//! - кадр: имя `char[16]` (без scale/translate — позиции сырые f32), затем
//!   `num_vertices × 16` байт: pos `3×f32` + i32 (всегда 1, назначение неясно — паддинг);
//! - у 101 файла после `ofs_end` дописан хвост `num_vertices × 4×f32` —
//!   запечённые пер-вершинные цвета RGBA ([`OsmModel::colors`]).

use anyhow::{bail, ensure, Result};

use crate::cursor::{count, Cursor};
use crate::Tri;

pub const MAGIC: &[u8; 4] = b"IDP2";
pub const VERSION: i32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OsmHeader {
    pub version: i32,
    pub skin_width: i32,
    pub skin_height: i32,
    pub frame_size: i32,
    pub num_skins: i32,
    pub num_vertices: i32,
    pub num_st: i32,
    pub num_tris: i32,
    pub num_glcmds: i32,
    pub num_frames: i32,
    pub ofs_skins: i32,
    pub ofs_st: i32,
    pub ofs_tris: i32,
    pub ofs_frames: i32,
    pub ofs_glcmds: i32,
    pub ofs_end: i32,
}

#[derive(Debug, Clone)]
pub struct OsmFrame {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
}

#[derive(Debug, Clone)]
pub struct OsmModel {
    pub header: OsmHeader,
    pub skins: Vec<String>,
    pub uv: Vec<[f32; 2]>,
    pub tris: Vec<Tri>,
    pub frames: Vec<OsmFrame>,
    /// Запечённые пер-вершинные цвета из хвоста файла — по одному RGBA на
    /// ИСХОДНУЮ вершину (`colors.len() == num_vertices`). `None` — хвоста нет.
    ///
    /// Хвоста в стандартном MD2 не бывает: это приписка GSC сразу за
    /// `ofs_end`, `num_vertices × 4×f32`. Пересчёт по 3897 `.osm` копии Steam:
    /// хвост есть ровно у 101 файла, все в `data/actors/env` (деревья, кусты,
    /// трава, пустынные растения), и у всех 101 его длина — РОВНО
    /// `num_vertices × 16` байт; у остальных 3796 `size == ofs_end`, и это
    /// норма, а не ошибка разбора. Пример: `env/pine1.osm` — `num_vertices`
    /// 1201, `ofs_end` 66684, размер файла 85900 (85900 − 66684 = 1201 × 16).
    ///
    /// Порядок компонент проверен по данным, а не по аналогии: ЧЕТВЁРТЫЙ
    /// dword всех 98196 вершин 101 файла — ровно `0x3f80_0000` (f32 1.0), а
    /// первые три меняются (общий диапазон 0.112…1.0), значит альфа стоит
    /// последней и это RGBA, а не ARGB.
    ///
    /// **Это не только яркость: у части носителей запечён настоящий ТОН.**
    /// У 95142 вершин из 98196 первые три компоненты равны (серая яркость), у
    /// 3054 расходятся, и это не шум округления: разброс `max−min` ≥ 0.05 у
    /// 1514 из них, максимум 0.3018 — `env/spruce2.osm`, вершина 331 =
    /// `(0.9648, 0.9200, 0.6631, 1.0)`. Тёплый тон систематический у пустынных
    /// кустов (`desert3.3` 665 вершин, `desert5.1` 313, `desert5.3` 238,
    /// `desert3.2` 173, `desert3.1` 118) и встречается вне пустыни (`spruce2`
    /// 7). Свёртка RGB в одно значение яркости потеряла бы эти оттенки.
    ///
    /// Что это запечено освещение, а не нормали: длина вектора из первых трёх
    /// компонент не единичная (у `pine1` первая вершина 0.3446 × 3 → 0.597), а
    /// значение растёт с высотой — по `pine1` корреляция со `z` вершины 0.914,
    /// нижние 10 % кроны в среднем 0.464, верхние 10 % — 0.938 (тень кроны).
    ///
    /// Шейдер деревьев умножает свет на RGB × 2.5 только при `vertexColor == 1`
    /// (`tree.pvl.id6.vert:1,31–34`). В штатном режиме `vertexColor = 0`
    /// (`docs/spec/tree-id6-shaders.md` §8). Импортёр сохраняет исходные RGBA.
    pub colors: Option<Vec<[f32; 4]>>,
}

pub fn parse(bytes: &[u8]) -> Result<OsmModel> {
    let mut c = Cursor::new(bytes);
    let magic = c.take(4)?;
    if magic != MAGIC {
        bail!("не .osm: магия {:?}, ожидалась IDP2", magic);
    }
    let header = OsmHeader {
        version: c.i32()?,
        skin_width: c.i32()?,
        skin_height: c.i32()?,
        frame_size: c.i32()?,
        num_skins: c.i32()?,
        num_vertices: c.i32()?,
        num_st: c.i32()?,
        num_tris: c.i32()?,
        num_glcmds: c.i32()?,
        num_frames: c.i32()?,
        ofs_skins: c.i32()?,
        ofs_st: c.i32()?,
        ofs_tris: c.i32()?,
        ofs_frames: c.i32()?,
        ofs_glcmds: c.i32()?,
        ofs_end: c.i32()?,
    };
    ensure!(
        header.version == VERSION,
        "версия MD2 {} != 8",
        header.version
    );

    let num_skins = count(header.num_skins, "num_skins")?;
    let num_vertices = count(header.num_vertices, "num_vertices")?;
    let num_st = count(header.num_st, "num_st")?;
    let num_tris = count(header.num_tris, "num_tris")?;
    let num_frames = count(header.num_frames, "num_frames")?;
    let frame_size = count(header.frame_size, "frame_size")?;
    ensure!(
        frame_size == 16 + num_vertices * 16,
        "frame_size {} != 16 + num_vertices*16",
        frame_size
    );

    // Скины: имена по 64 байта (в файлах GSC — заглушка «SkinBitMap::::…»).
    let mut skins = Vec::with_capacity(num_skins);
    let mut c = Cursor::at(bytes, count(header.ofs_skins, "ofs_skins")?);
    for _ in 0..num_skins {
        let raw = c.take(64)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(64);
        skins.push(String::from_utf8_lossy(&raw[..end]).into_owned());
    }

    // Текстурные координаты: 2×f32.
    let mut uv = Vec::with_capacity(num_st);
    let mut c = Cursor::at(bytes, count(header.ofs_st, "ofs_st")?);
    for _ in 0..num_st {
        uv.push([c.f32()?, c.f32()?]);
    }

    // Треугольники: 3 индекса вершин + 3 индекса st, всё i32.
    let mut tris = Vec::with_capacity(num_tris);
    let mut c = Cursor::at(bytes, count(header.ofs_tris, "ofs_tris")?);
    for _ in 0..num_tris {
        let v = [c.u32()?, c.u32()?, c.u32()?];
        let st = [c.u32()?, c.u32()?, c.u32()?];
        for &i in &v {
            ensure!(
                (i as usize) < num_vertices,
                "индекс вершины {i} вне диапазона"
            );
        }
        for &i in &st {
            ensure!((i as usize) < num_st, "индекс st {i} вне диапазона");
        }
        tris.push(Tri { v, st });
    }

    // Кадры: char[16] имя + вершины (pos 3×f32 + i32-паддинг).
    let mut frames = Vec::with_capacity(num_frames);
    let mut c = Cursor::at(bytes, count(header.ofs_frames, "ofs_frames")?);
    for _ in 0..num_frames {
        let raw = c.take(16)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(16);
        let name = String::from_utf8_lossy(&raw[..end]).into_owned();
        let mut positions = Vec::with_capacity(num_vertices);
        for _ in 0..num_vertices {
            positions.push(c.vec3()?);
            let _pad = c.i32()?; // всегда 1 во всех файлах игры
        }
        frames.push(OsmFrame { name, positions });
    }

    let colors = parse_colors(bytes, count(header.ofs_end, "ofs_end")?, num_vertices)?;

    Ok(OsmModel {
        header,
        skins,
        uv,
        tris,
        frames,
        colors,
    })
}

/// Хвост цветов за `ofs_end`. Длина хвоста должна быть РОВНО
/// `num_vertices × 16`: так у всех 101 носителя игры. Пустой хвост — штатный
/// случай (3796 файлов), любой другой размер — незнакомая приписка, читать её
/// вслепую нельзя.
fn parse_colors(
    bytes: &[u8],
    ofs_end: usize,
    num_vertices: usize,
) -> Result<Option<Vec<[f32; 4]>>> {
    ensure!(
        ofs_end <= bytes.len(),
        "ofs_end {ofs_end} за концом файла ({} байт)",
        bytes.len()
    );
    let tail = bytes.len() - ofs_end;
    if tail == 0 {
        return Ok(None);
    }
    ensure!(
        tail == num_vertices * 16,
        "хвост {tail} байт != num_vertices*16 ({})",
        num_vertices * 16
    );
    let mut c = Cursor::at(bytes, ofs_end);
    let mut colors = Vec::with_capacity(num_vertices);
    for _ in 0..num_vertices {
        colors.push([c.f32()?, c.f32()?, c.f32()?, c.f32()?]);
    }
    Ok(Some(colors))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_i32(buf: &mut Vec<u8>, v: i32) {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn put_f32(buf: &mut Vec<u8>, v: f32) {
        buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Синтетический .osm: 1 скин, 3 вершины, 3 st, 1 треугольник, 2 кадра,
    /// плюс «хвост» после ofs_end (как у ~100 реальных файлов).
    fn synthetic() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(MAGIC);
        let frame_size = 16 + 3 * 16;
        let ofs_skins = 68;
        let ofs_st = ofs_skins + 64;
        let ofs_tris = ofs_st + 3 * 8;
        let ofs_frames = ofs_tris + 24;
        let ofs_end = ofs_frames + 2 * frame_size;
        for v in [
            VERSION, 16, 16, frame_size, 1, 3, 3, 1, 0, 2, ofs_skins, ofs_st, ofs_tris, ofs_frames,
            ofs_end, ofs_end,
        ] {
            put_i32(&mut b, v);
        }
        assert_eq!(b.len(), 68);
        b.extend_from_slice(b"skin.dds");
        b.resize(ofs_st as usize, 0);
        for stv in [[0.0f32, 0.0], [1.0, 0.0], [0.5, 1.0]] {
            put_f32(&mut b, stv[0]);
            put_f32(&mut b, stv[1]);
        }
        for idx in [0i32, 1, 2, 0, 1, 2] {
            put_i32(&mut b, idx);
        }
        for frame in 0..2 {
            let mut name = [0u8; 16];
            name[..7].copy_from_slice(b"FRAME 0");
            name[7] = b'0' + frame as u8;
            b.extend_from_slice(&name);
            for v in 0..3 {
                put_f32(&mut b, v as f32 + frame as f32); // x
                put_f32(&mut b, 0.5); // y
                put_f32(&mut b, 2.0); // z
                put_i32(&mut b, 1); // паддинг
            }
        }
        assert_eq!(b.len(), ofs_end as usize);
        // Хвост: пер-вершинные цвета RGBA f32 (как у 101 реального файла).
        for v in 0..3 {
            for c in [0.25f32 * v as f32, 0.5, 0.75, 1.0] {
                put_f32(&mut b, c);
            }
        }
        b
    }

    #[test]
    fn parses_synthetic() {
        let m = parse(&synthetic()).unwrap();
        assert_eq!(m.header.num_frames, 2);
        assert_eq!(m.skins, vec!["skin.dds".to_string()]);
        assert_eq!(m.uv.len(), 3);
        assert_eq!(m.uv[2], [0.5, 1.0]);
        assert_eq!(m.tris.len(), 1);
        assert_eq!(m.tris[0].v, [0, 1, 2]);
        assert_eq!(m.tris[0].st, [0, 1, 2]);
        assert_eq!(m.frames.len(), 2);
        assert_eq!(m.frames[0].name, "FRAME 00");
        assert_eq!(m.frames[1].positions[2], [3.0, 0.5, 2.0]);
        assert_eq!(
            m.colors.as_deref(),
            Some(
                [
                    [0.0, 0.5, 0.75, 1.0],
                    [0.25, 0.5, 0.75, 1.0],
                    [0.5, 0.5, 0.75, 1.0]
                ]
                .as_slice()
            )
        );
    }

    /// Хвоста нет — это норма (3796 файлов игры), а не ошибка разбора.
    #[test]
    fn parses_without_color_tail() {
        let full = synthetic();
        let ofs_end = i32::from_le_bytes(full[64..68].try_into().unwrap()) as usize;
        let m = parse(&full[..ofs_end]).unwrap();
        assert_eq!(m.colors, None);
        assert_eq!(m.frames.len(), 2);
    }

    /// Незнакомый по длине хвост читать вслепую нельзя.
    #[test]
    fn rejects_odd_color_tail() {
        let mut b = synthetic();
        b.truncate(b.len() - 4);
        assert!(parse(&b).is_err());
    }

    #[test]
    fn rejects_bad_magic() {
        let mut b = synthetic();
        b[0] = b'X';
        assert!(parse(&b).is_err());
    }

    /// Живые файлы игры: перепись носителей хвоста по ВСЕМУ `data/actors`.
    ///
    /// Числа считаются здесь, а не берутся из чужой заметки: 3897 `.osm`,
    /// из них 101 с хвостом, и у каждого носителя хвост — ровно
    /// `num_vertices × 16`. Заголовок читается сырым (68 байт + размер файла),
    /// без разбора кадров, иначе перепись стоила бы секунды.
    #[test]
    fn real_color_tail_census() {
        let Ok(dir) = crate::find_game_dir(None) else {
            return;
        };
        let mut files = Vec::new();
        crate::text::collect_files(&dir.join("data").join("actors"), "osm", &mut files);
        files.sort();
        assert_eq!(files.len(), 3897, "число .osm в data/actors");
        let mut carriers = Vec::new();
        for path in &files {
            let bytes = std::fs::read(path).unwrap();
            assert!(bytes.len() >= 68, "{}: короче заголовка", path.display());
            let dword = |i: usize| {
                i32::from_le_bytes(bytes[4 + i * 4..8 + i * 4].try_into().unwrap()) as usize
            };
            let (num_vertices, ofs_end) = (dword(5), dword(15));
            let tail = bytes.len() - ofs_end;
            if tail == 0 {
                continue;
            }
            assert_eq!(
                tail,
                num_vertices * 16,
                "{}: хвост не кратен вершинам",
                path.display()
            );
            carriers.push(path.clone());
        }
        assert_eq!(carriers.len(), 101, "носителей вершинных цветов");
        // Все носители — окружение: ни один юнит и ни одно здание цветов не несёт.
        for path in &carriers {
            let dir_name = path.parent().unwrap().file_name().unwrap();
            assert_eq!(dir_name, "env", "{}", path.display());
        }
    }

    /// Живые файлы: полный разбор носителя и не-носителя.
    ///
    /// `pine1.osm` — 1201 вершины, диапазон яркости 0.3412…1.0, альфа ровно 1.0
    /// у всех вершин; сосна темнее внизу (запечённая тень кроны). Контроль —
    /// меш юнита: у него хвоста нет, и это не ошибка.
    #[test]
    fn real_pine_vertex_colors() {
        let Ok(dir) = crate::find_game_dir(None) else {
            return;
        };
        let env = dir.join("data").join("actors").join("env");
        let m = parse(&std::fs::read(env.join("pine1.osm")).unwrap()).unwrap();
        let colors = m.colors.as_ref().expect("у pine1.osm есть хвост цветов");
        assert_eq!(m.header.num_vertices, 1201);
        assert_eq!(colors.len(), 1201);
        assert!(colors.iter().all(|c| c[3] == 1.0), "альфа всюду 1.0");
        let lo = colors.iter().map(|c| c[0]).fold(f32::MAX, f32::min);
        let hi = colors.iter().map(|c| c[0]).fold(f32::MIN, f32::max);
        assert!((lo - 0.3412).abs() < 1e-3, "минимум яркости {lo}");
        assert!((hi - 1.0).abs() < 1e-6, "максимум яркости {hi}");
        // Тень кроны: низ дерева темнее верха (z — вверх, кадр один).
        let pos = &m.frames[0].positions;
        let mut order: Vec<usize> = (0..pos.len()).collect();
        order.sort_by(|&a, &b| pos[a][2].total_cmp(&pos[b][2]));
        let n = order.len() / 10;
        let avg =
            |part: &[usize]| part.iter().map(|&i| colors[i][0]).sum::<f32>() / part.len() as f32;
        let (bottom, top) = (avg(&order[..n]), avg(&order[order.len() - n..]));
        assert!(bottom < 0.55 && top > 0.85, "низ {bottom}, верх {top}");

        // Не-носитель: меш пехотинца. Хвоста нет — штатный случай.
        let mut units = Vec::new();
        crate::text::collect_files(&dir.join("data").join("actors"), "osm", &mut units);
        let plain = units
            .iter()
            .find(|p| p.parent().unwrap().file_name().unwrap() != "env")
            .expect("в игре есть .osm вне env");
        let m = parse(&std::fs::read(plain).unwrap()).unwrap();
        assert_eq!(m.colors, None, "{}", plain.display());
    }

    #[test]
    fn rejects_out_of_range_index() {
        let mut b = synthetic();
        // индекс вершины первого треугольника → 99
        let ofs_tris = 68 + 64 + 24;
        b[ofs_tris..ofs_tris + 4].copy_from_slice(&99i32.to_le_bytes());
        assert!(parse(&b).is_err());
    }
}
