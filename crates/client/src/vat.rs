//! VAT-бейк (vertex animation texture) крауд-рендера — чистые байты, без GPU.
//!
//! Раскладка (контракт M3, пункт «VAT-бейк»): texel (x, y) = (номер
//! рендер-вершины, глобальный номер кадра); ширина текстуры = число вершин,
//! высота = число кадров. Каждый texel — 4 × f16 little-endian:
//! позиции (x, y, z, 1), нормали (x, y, z, 0). Циклы `.aaf` адресуют строки
//! диапазонами `start..start+len`.
//!
//! Координаты запекаются сразу в базис Bevy и в конвенцию клиента
//! «перёд = −Z» (см. [`to_bevy`]: `(x, y, z) → (−x, z, y)`), в мировом
//! масштабе (`scaleproperty.DefaultScale` объекта, [`importer::ObjectScale`]),
//! поэтому трансформ юнита остаётся «позиция + yaw», масштаб 1 — нормаль
//! можно вращать матрицей модели.
//!
//! Единой константы масштаба у клиента больше НЕТ: в оригинале каждый объект
//! несёт своё число в `.prop`, и 1 мировая единица = 1 тайл = 2 метра
//! (спека `docs/spec/model-scale.md` §3.1, §3.6).
//!
//! Кэш — `asset-cache/{sid}.vat.bin` (bincode), протухает при смене
//! [`VAT_CACHE_VERSION`], версии кэша importer или масштаба.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

/// v1 — первый формат (позиции+нормали RGBA16F, базис Bevy, масштаб запечён);
/// v2 — перёд модели совмещён с −Z Bevy (разворот 180°, см. [`to_bevy`]);
/// v3 — масштаб больше не общая константа 0.57, а `DefaultScale` объекта
/// (вектор в модельных осях, `docs/spec/model-scale.md`).
pub const VAT_CACHE_VERSION: u32 = 3;

/// Запечённые текстуры одного класса юнита (байты «как в GPU»).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VatBake {
    pub sid: String,
    /// Ширина текстур = число рендер-вершин.
    pub width: u32,
    /// Высота текстур = число кадров.
    pub height: u32,
    /// Rgba16Float: (x, y, z, 1) на texel, f16 LE, строки — кадры.
    pub pos_rgba16: Vec<u8>,
    /// Rgba16Float: (x, y, z, 0), та же раскладка.
    pub nrm_rgba16: Vec<u8>,
    /// AABB по ВСЕМ кадрам (базис Bevy, мировой масштаб) — куллинг не должен
    /// «моргать», когда пика выходит за габарит кадра 0.
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Модельные координаты игры → модельные координаты Bevy: одна операция
/// совмещает и вертикаль (игра z-вверх → Bevy y-вверх), и «перёд».
///
/// Модели GSC смотрят в **−Y игры** — проверено по геометрии всех четырёх
/// классов (scratchpad m3, анализатор `front`): выпад пики/мушкета/шпаги в
/// attack-кадрах уходит в −Y (dy до −3.0 при габарите тела ±0.7), барабан
/// барабанщика выпирает в −Y. Конвенция клиента (шапка main.rs): «перёд»
/// юнита — −Z Bevy. Чистая конвертация осей `(x, z, −y)` отправляла −Y игры
/// в +Z Bevy — модели ходили задом наперёд. Поэтому здесь конвертация осей
/// СРАЗУ композирована с разворотом на 180° вокруг вертикали:
/// `(x, y, z) → (−x, z, y)` — это поворот (det = +1, зеркала нет),
/// −Y игры → −Z Bevy, верх остаётся верхом.
pub fn to_bevy(p: [f32; 3]) -> [f32; 3] {
    [-p[0], p[2], p[1]]
}

/// Вершина модели × `DefaultScale` объекта — покомпонентно и В МОДЕЛЬНЫХ осях
/// (`docs/spec/model-scale.md` §3.1). Общий вход всех потребителей: юниты
/// (VAT), здания, окружение, маркеры.
pub fn scaled(p: [f32; 3], scale: [f32; 3]) -> [f32; 3] {
    [p[0] * scale[0], p[1] * scale[1], p[2] * scale[2]]
}

/// Вершина модели сразу в мировые оси Bevy: `to_bevy(p · DefaultScale)`.
pub fn to_world(p: [f32; 3], scale: [f32; 3]) -> [f32; 3] {
    to_bevy(scaled(p, scale))
}

/// M4-shot-timing §5. Только проверенные модели и стволы. У дип-вариантов
/// имя класса может отличаться от имени реально загруженной геометрии.
pub fn attach_musket(model: &importer::UnitModel, cycles: &mut crate::logic::anim::ClassCycles) {
    let Some(mesh) = model.mesh_path.file_stem().and_then(|name| name.to_str()) else {
        return;
    };
    let slot = match mesh {
        "musketeerspa" | "musketeeraus" | "strelet" | "dragoon" | "kingmusketeer"
        | "dragoon18fra" | "dragoonpol" | "dragoon18" | "dragoon18net" | "dragoon18pie"
        | "dragoon18dip" | "lightcavalry" | "lightcavalrydip" => 0,
        "musketeer" | "musketeerpol" | "musketeernet" | "pandur" | "chasseur" | "highlander"
        | "serdiuk" | "jannisary" | "musketeersco" | "gauduk" | "pandurhun" | "jagerpor"
        | "jagerswi" | "musketeer18" | "musketeer18pru" | "musketeer18bav" | "musketeer18den"
        | "musketeer18sax" | "grenadier" | "grenadierpru" | "grenadiersax" | "grenadierhun"
        | "grenadierden" | "grenadierbav" => 1,
        _ => return,
    };
    let name = if slot == 0 { "attack0" } else { "attack1" };
    let Some(clip) = model.cycles.iter().find(|c| c.name == name) else {
        return;
    };
    if clip.start > clip.end || clip.end as usize >= model.frames.len() {
        return;
    }
    cycles.musket_clip = Some((
        slot,
        crate::logic::anim::CycleRange {
            start: clip.start,
            len: clip.end - clip.start + 1,
        },
    ));
    // actors/units/<mesh>.oss, animations/aaf/<mesh>.aaf:7, attack1.
    // На этих мешах крайние вершины образуют острие штыка. Указаны
    // первые индексы двух треугольников торца ствола после импорта.
    let first = match mesh {
        "musketeer18" => 33,
        "musketeer18pru" => 763,
        "musketeer18bav" => 919,
        "musketeer18den" => 66,
        "musketeer18sax" => 934,
        "grenadier" => 854,
        "grenadierpru" => 714,
        "grenadiersax" => 716,
        "grenadierhun" => 593,
        "grenadierden" => 66,
        "grenadierbav" => 43,
        _ => {
            cycles.muzzle_track = front_cap_track(model, clip.start as usize);
            return;
        }
    };
    cycles.muzzle_track = if clip.start == 99 {
        barrel_track(model, first)
    } else {
        None
    };
}

fn barrel_track(model: &importer::UnitModel, first: u32) -> Option<Vec<[f32; 3]>> {
    let [a, b, c, d] = [first, first + 1, first + 2, first + 3];
    // Если меш заменён, оставить штатную точку source.pfx:170–174.
    let faces = || model.indices.chunks_exact(3);
    if !faces().any(|face| face == [a, b, c]) || !faces().any(|face| face == [c, d, a]) {
        return None;
    }
    let indices = [a, b, c, d].map(|i| i as usize);
    let firing = model.frames.get(99)?;
    let point = |i| firing.get(i).map(|p| to_world(*p, model.scale.xyz));
    let p = point(indices[0])?;
    let q = point(indices[2])?;
    // Диагональ сечения измерена в каждом OSS в первом кадре 99.
    let diameter = (p[0] - q[0]).hypot(p[1] - q[1]);
    if !(0.017..=0.020).contains(&diameter) || (p[2] - q[2]).abs() > 0.003 {
        return None;
    }
    cap_track(model, &indices)
}

/// Track a compact front cap on a validated weapon mesh. The vertex set is
/// selected once in the firing pose, then follows the same vertices through
/// every morph. Quantize like VAT so the anchor follows rendered positions.
pub fn front_cap_track(model: &importer::UnitModel, firing_row: usize) -> Option<Vec<[f32; 3]>> {
    let vertex = |p| to_world(p, model.scale.xyz).map(|v| half::f16::from_f32(v).to_f32());
    let firing = model.frames.get(firing_row)?;
    let positions: Vec<_> = firing.iter().copied().map(vertex).collect();
    let front = positions.iter().map(|p| p[2]).reduce(f32::min)?;
    // The inspected rifle has a compact, approximately planar barrel cap.
    // Reject broad front surfaces (for example a shield or a foot).
    let indices: Vec<_> = positions
        .iter()
        .enumerate()
        .filter_map(|(i, p)| (p[2] <= front + 0.025).then_some(i))
        .collect();
    if indices.len() < 3 {
        return None;
    }
    let first = positions[indices[0]];
    if indices.iter().any(|&i| {
        let p = positions[i];
        (p[0] - first[0]).hypot(p[1] - first[1]) > 0.08
    }) {
        return None;
    }
    cap_track(model, &indices)
}

fn cap_track(model: &importer::UnitModel, indices: &[usize]) -> Option<Vec<[f32; 3]>> {
    model
        .frames
        .iter()
        .map(|frame| {
            let mut center = [0.0; 3];
            for &i in indices {
                let p = to_world(*frame.get(i)?, model.scale.xyz);
                for axis in 0..3 {
                    center[axis] += half::f16::from_f32(p[axis]).to_f32();
                }
            }
            Some(center.map(|v| v / indices.len() as f32))
        })
        .collect()
}

fn push_f16(out: &mut Vec<u8>, v: [f32; 4]) {
    for c in v {
        out.extend_from_slice(&half::f16::from_f32(c).to_bits().to_le_bytes());
    }
}

/// Бейк VAT из готовой модели importer'а. `scale` — `DefaultScale` объекта в
/// МОДЕЛЬНЫХ осях игры (z вверх): множитель применяется до [`to_bevy`], иначе
/// анизотропный паром сплющило бы не по той оси
/// (`docs/spec/model-scale.md` §5.3).
pub fn bake(model: &importer::UnitModel, scale: [f32; 3]) -> VatBake {
    let verts = model.vertex_count();
    let frames = model.frame_count();
    let mut pos = Vec::with_capacity(verts * frames * 8);
    let mut nrm = Vec::with_capacity(verts * frames * 8);
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];

    for frame in &model.frames {
        // Нормали считаются в базисе игры (та же геометрия), поворот — после.
        let normals = importer::smooth_normals(frame, &model.indices);
        for (p, n) in frame.iter().zip(&normals) {
            let p = to_bevy(scaled(*p, scale));
            let n = to_bevy(*n);
            for c in 0..3 {
                min[c] = min[c].min(p[c]);
                max[c] = max[c].max(p[c]);
            }
            push_f16(&mut pos, [p[0], p[1], p[2], 1.0]);
            push_f16(&mut nrm, [n[0], n[1], n[2], 0.0]);
        }
    }

    VatBake {
        sid: model.sid.clone(),
        width: verts as u32,
        height: frames as u32,
        pos_rgba16: pos,
        nrm_rgba16: nrm,
        min,
        max,
    }
}

/// Ключ кэша: версия формата VAT, версия кэша importer (модель — вход бейка)
/// и точные биты масштаба по трём осям.
type CacheHeader = (u32, u32, [u32; 3]);

fn cache_header(scale: [f32; 3]) -> CacheHeader {
    (
        VAT_CACHE_VERSION,
        importer::CACHE_VERSION,
        [scale[0].to_bits(), scale[1].to_bits(), scale[2].to_bits()],
    )
}

/// Бейк с кэшем в `dir` (клиент передаёт `importer::cache_dir()`).
/// Возвращает `(бейк, попадание_в_кэш)`.
/// Счётчик имён временных файлов кэша: два потока не должны выбрать одно имя.
static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

pub fn load_or_bake(dir: &Path, model: &importer::UnitModel, scale: [f32; 3]) -> (VatBake, bool) {
    let file = dir.join(format!("{}.vat.bin", model.sid));
    if let Ok(bytes) = fs::read(&file) {
        if let Ok(((header, baked), _)) = bincode::serde::decode_from_slice::<
            (CacheHeader, VatBake),
            _,
        >(&bytes, bincode::config::standard())
        {
            if header == cache_header(scale)
                && baked.sid == model.sid
                && baked.width as usize == model.vertex_count()
                && baked.height as usize == model.frame_count()
            {
                return (baked, true);
            }
        }
        // повреждён или устарел — перепекаем ниже
    }
    let baked = bake(model, scale);
    if fs::create_dir_all(dir).is_ok() {
        if let Ok(bytes) = bincode::serde::encode_to_vec(
            (cache_header(scale), &baked),
            bincode::config::standard(),
        ) {
            // Запись ЧЕРЕЗ ВРЕМЕННЫЙ ФАЙЛ и переименование. С N-P18 классы
            // разбираются в нескольких потоках сразу, и две задачи могут
            // печь одну и ту же часть (конь у всей конницы, колесо у всей
            // артиллерии). Прямая `fs::write` в общий путь дала бы либо
            // отказ по разделению доступа, либо рваный файл, который следующий
            // запуск честно перепёк бы — то есть кэш переставал бы работать.
            // Переименование атомарно и на Windows (`MoveFileEx` с заменой).
            let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp = dir.join(format!("{}.{}.{n}.tmp", model.sid, std::process::id()));
            if fs::write(&tmp, bytes).is_ok() && fs::rename(&tmp, &file).is_err() {
                let _ = fs::remove_file(&tmp);
            }
        }
    }
    (baked, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use importer::UnitModel;
    use std::path::PathBuf;

    /// Синтетическая мини-модель: 2 кадра × 3 вершины (один треугольник в
    /// плоскости XY игры — нормаль +Z игры = +Y Bevy).
    fn mini_model() -> UnitModel {
        UnitModel {
            sid: "mini".into(),
            mesh_path: PathBuf::new(),
            scale: importer::ObjectScale::default(),
            texture_path: None,
            team_mask: true,
            material: None,
            fps: 30,
            cycles: Vec::new(),
            frames: vec![
                vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[0.5, 0.0, 0.0], [1.0, 0.0, 2.0], [0.0, 1.0, 0.0]],
            ],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            colors: None,
        }
    }

    #[test]
    #[ignore = "требует установленную игру"]
    fn installed_musket_caps_follow_the_actual_attack_slots() {
        let dir = importer::find_game_dir(None).unwrap();
        for (sid, slot, frame) in [
            ("jannisary", 1, 99),
            ("musketeer", 1, 99),
            ("musketeeraus", 0, 32),
            ("strelet", 0, 32),
            ("dragoon", 0, 592),
            ("musketeer18", 1, 99),
            ("musketeer18bav", 1, 99),
            ("musketeer18den", 1, 99),
            ("musketeer18sax", 1, 99),
            ("grenadier", 1, 99),
            ("grenadierpru", 1, 99),
            ("grenadiersax", 1, 99),
            ("grenadierhun", 1, 99),
            ("grenadierden", 1, 99),
            ("grenadierbav", 1, 99),
            ("musketeer18pru", 1, 99),
        ] {
            let model = importer::load_unit(&dir, sid).unwrap();
            let (mut cycles, _) = crate::logic::anim::resolve_cycles(
                sid,
                &model.cycles,
                model.frame_count() as u32,
                model.fps,
            );
            attach_musket(&model, &mut cycles);
            let (weapon, clip) = cycles
                .musket_clip
                .unwrap_or_else(|| panic!("{sid}: нет клипа"));
            assert_eq!((weapon, clip.start), (slot, frame), "{sid}");
            let track = cycles
                .muzzle_track
                .unwrap_or_else(|| panic!("{sid}: нет трека"));
            let p = track[frame as usize];
            println!("{sid}: slot={weapon} row={frame} tip={p:?}");
            assert!(p[2] < -0.5 && p[1] > 0.5, "{sid}: {p:?}");
            if sid == "jannisary" {
                for (value, expected) in p.into_iter().zip([0.10724, 0.79578, -0.82996]) {
                    assert!((value - expected).abs() < 0.001);
                }
                assert!((track[102][2] + 0.769).abs() < 0.01);
            }
            if sid.starts_with("musketeer18") || sid.starts_with("grenadier") {
                let front = model.frames[99]
                    .iter()
                    .map(|pos| to_world(*pos, model.scale.xyz)[2])
                    .reduce(f32::min)
                    .unwrap();
                assert!(p[2] - front > 0.18, "{sid}: торец на штыке");
                assert!(track[102][2] > p[2] + 0.06, "{sid}: нет отдачи");
                if sid == "musketeer18" {
                    assert_eq!(p, [0.0987854, 0.7772217, -0.77197266]);
                }
            }
        }
    }

    #[test]
    fn barrel_track_rejects_changed_topology_and_missing_vertices() {
        let mut model = mini_model();
        model.frames = vec![vec![[0.; 3]; 4]; 100];
        model.frames[99][2] = [0.018, 0., 0.];
        model.indices = vec![0, 1, 2, 2, 3, 0];
        assert!(barrel_track(&model, 0).is_some());
        model.indices[4] = 1;
        assert!(barrel_track(&model, 0).is_none());
        model.indices[4] = 3;
        model.frames[0].pop();
        assert!(barrel_track(&model, 0).is_none());
    }

    #[test]
    fn front_cap_tracks_the_same_morph_vertices() {
        let mut model = mini_model();
        model.frames = vec![
            vec![
                [0., -1., 0.5],
                [0.02, -1., 0.5],
                [0., -1., 0.52],
                [0., 0., 0.],
            ],
            vec![
                [0., -0.5, 0.6],
                [0.02, -0.5, 0.6],
                [0., -0.5, 0.62],
                [0., -2., 0.],
            ],
        ];
        let track = front_cap_track(&model, 0).unwrap();
        assert!((track[0][2] + 1.0).abs() < 1e-6);
        assert!((track[1][2] + 0.5).abs() < 1e-6);
        assert!(track[1][1] > track[0][1]);
        model.frames[0][1][0] = 1.0;
        assert!(front_cap_track(&model, 0).is_none());
    }

    fn f16_le(v: f32) -> [u8; 2] {
        half::f16::from_f32(v).to_bits().to_le_bytes()
    }

    /// Байты texel'а (vid, frame) позиции.
    fn pos_texel(b: &VatBake, vid: u32, frame: u32) -> &[u8] {
        let off = ((frame * b.width + vid) * 8) as usize;
        &b.pos_rgba16[off..off + 8]
    }

    #[test]
    fn pikeman_idle_silhouette_survives_vat_bake() {
        let Ok(dir) = importer::find_game_dir(None) else {
            return;
        };
        // pikeman.prop:9–10 → pikeman.actor:6. Индексы исходного меша,
        // до разворачивания пар (вершина, UV), см. N-C120 §3.1.
        let model = importer::load_unit_uncached(&dir, "pikeman").unwrap();
        let mesh = importer::oss::parse(&std::fs::read(&model.mesh_path).unwrap()).unwrap();
        assert_eq!((mesh.num_bones, mesh.num_frames), (20, 312));
        assert_eq!((mesh.bind_positions.len(), mesh.tris.len()), (733, 1062));
        let shaft = |i: usize| mesh.influences[i] == [(19, 1.0)];
        assert_eq!((0..733).filter(|&i| shaft(i)).count(), 13);
        assert!((mesh.bind_positions[257][2] - 3.5164).abs() < 0.001);
        for f in 209..=258 {
            // animations/aaf/pikeman.aaf:11, idle.
            let frame = mesh.bake_frame(f);
            let top = frame[257];
            let length = (0..3)
                .map(|i| (top[i] - frame[249][i]).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!((length - 3.07).abs() < 0.01);
            assert!(frame
                .iter()
                .enumerate()
                .all(|(i, p)| shaft(i) || top[2] - p[2] >= 1.10));
        }
        assert!(bake(&model, model.scale.xyz).max[1] >= 1.68);
    }

    #[test]
    fn layout_is_byte_exact() {
        // Контракт M3, тест 7: texel = (вершина, кадр), поканально f16 LE.
        let b = bake(&mini_model(), [1.0; 3]);
        assert_eq!((b.width, b.height), (3, 2));
        assert_eq!(b.pos_rgba16.len(), 3 * 2 * 8);
        assert_eq!(b.nrm_rgba16.len(), 3 * 2 * 8);

        // Кадр 0, вершина 1: игра (1,0,0) → Bevy (−1, 0, 0): f16-биты известны.
        let expect: Vec<u8> = [f16_le(-1.0), f16_le(0.0), f16_le(0.0), f16_le(1.0)].concat();
        assert_eq!(pos_texel(&b, 1, 0), &expect[..]);

        // Кадр 1, вершина 1: игра (1,0,2) → Bevy (−1, 2, 0).
        let expect: Vec<u8> = [f16_le(-1.0), f16_le(2.0), f16_le(0.0), f16_le(1.0)].concat();
        assert_eq!(pos_texel(&b, 1, 1), &expect[..]);

        // Точные битовые образы f16: −1.0 = 0xBC00, 2.0 = 0x4000, −0.5 = 0xB800.
        assert_eq!(f16_le(-1.0), 0xBC00u16.to_le_bytes());
        assert_eq!(f16_le(2.0), 0x4000u16.to_le_bytes());
        // Кадр 1, вершина 0: x игры 0.5 → Bevy −0.5.
        assert_eq!(&pos_texel(&b, 0, 1)[0..2], &0xB800u16.to_le_bytes());
    }

    #[test]
    fn scale_bakes_into_positions() {
        let b = bake(&mini_model(), [2.0; 3]);
        // Кадр 1, вершина 1: игра (1,0,2) → Bevy (−1, 2, 0), ×2 → (−2, 4, 0).
        let expect: Vec<u8> = [f16_le(-2.0), f16_le(4.0), f16_le(0.0), f16_le(1.0)].concat();
        assert_eq!(pos_texel(&b, 1, 1), &expect[..]);
    }

    /// Анизотропный масштаб применяется в МОДЕЛЬНЫХ осях, до `to_bevy`
    /// (`docs/spec/model-scale.md` §5.3): множитель по z модели уезжает в
    /// высоту мира (y Bevy), а не в глубину.
    #[test]
    fn anisotropic_scale_follows_model_axes() {
        let b = bake(&mini_model(), [1.0, 1.0, 3.0]);
        // Кадр 1, вершина 1: игра (1, 0, 2) · (1,1,3) = (1, 0, 6) → Bevy (−1, 6, 0).
        let expect: Vec<u8> = [f16_le(-1.0), f16_le(6.0), f16_le(0.0), f16_le(1.0)].concat();
        assert_eq!(pos_texel(&b, 1, 1), &expect[..]);
        assert_eq!(to_world([1.0, 0.0, 2.0], [1.0, 1.0, 3.0]), [-1.0, 6.0, 0.0]);
    }

    #[test]
    fn normals_are_rotated_not_scaled() {
        let b = bake(&mini_model(), [2.0; 3]);
        // Кадр 0 — треугольник в XY игры: нормаль (0,0,1) → Bevy (−0, 1, 0);
        // −0.0 — битовый артефакт разворота X, к нулю не схлопывается.
        let expect: Vec<u8> = [f16_le(-0.0), f16_le(1.0), f16_le(0.0), f16_le(0.0)].concat();
        assert_eq!(&b.nrm_rgba16[0..8], &expect[..]);
    }

    #[test]
    fn aabb_spans_all_frames_scaled() {
        let b = bake(&mini_model(), [2.0; 3]);
        // Bevy-точки обоих кадров (×2): x∈[−2,0], y∈[0,4] (z игры), z∈[0,2].
        assert_eq!(b.min, [-2.0, 0.0, 0.0]);
        assert_eq!(b.max, [0.0, 4.0, 2.0]);
    }

    #[test]
    fn cache_roundtrip_and_invalidation() {
        let dir = std::env::temp_dir().join(format!("vat-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let model = mini_model();

        let (fresh, hit) = load_or_bake(&dir, &model, [1.0; 3]);
        assert!(!hit, "первый бейк — мимо кэша");
        let (cached, hit) = load_or_bake(&dir, &model, [1.0; 3]);
        assert!(hit, "повторный — из кэша");
        assert_eq!(fresh, cached);

        // Смена масштаба протухает кэш.
        let (rescaled, hit) = load_or_bake(&dir, &model, [2.0; 3]);
        assert!(!hit, "другой масштаб — перепекаем");
        assert_ne!(fresh.pos_rgba16, rescaled.pos_rgba16);

        let _ = fs::remove_dir_all(&dir);
    }
}
