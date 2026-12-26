//! Разбор звуковых библиотек `.snd` игры (текст с наследованием секций).
//!
//! Формат (`docs/spec/sounds.md` §5): текстовый конфиг из секций
//! `section.begin ... section.end`. Первая секция каждой библиотеки —
//! `<refkey> : section.begin` — задаёт умолчания и одновременно (если её
//! `Name` не пуст, как у музыки) является записью. Остальные секции —
//! `section.begin {refkey=<имя>}` — наследуют поля шаблона и переопределяют
//! нужные (`refkey=sound` у юнитов/интерфейса, `refkey=music` у музыки).
//!
//! Из полей нам важны `Name`, `Path`, `DefPriority`, `DefVolume`,
//! `DefMinDistance`, `DefMaxDistance`, `VolumeGroup` — реальные громкости и
//! приоритеты движка (скриптовая `loudness` — это только радиус сетки заявок).
//!
//! float здесь разрешён: importer не входит в детерминированное ядро.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Одна запись звуковой библиотеки после разворота наследования.
#[derive(Debug, Clone, PartialEq)]
pub struct SndEntry {
    /// Имя звука (`Name`) — по нему скрипты и код обращаются к сэмплу.
    pub name: String,
    /// Имя файла с расширением (базовое имя `Path`, напр. `musket1.ogg`).
    /// Пусто — путь в секции не задан.
    pub file: String,
    /// `DefPriority` — при нехватке 48 каналов движок держит громкие приоритеты.
    pub priority: f32,
    /// `DefVolume` — реальная громкость файла (0..1+).
    pub volume: f32,
    /// `DefMinDistance` — ближе неё звук на полной громкости.
    pub min_distance: f32,
    /// `DefMaxDistance`.
    pub max_distance: f32,
    /// `VolumeGroup` (`svgSFX`, `svgInterface`, `svgMusic`, `svgAmbient`).
    pub group: String,
}

/// Базовое имя пути `.\data\sounds\units\musket1.ogg` → `musket1.ogg`.
fn base_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .trim()
        .to_string()
}

fn num(fields: &HashMap<String, String>, key: &str, default: f32) -> f32 {
    fields
        .get(key)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(default)
}

/// Разобрать текст `.snd` в список записей (чистая функция — на ней тесты).
///
/// Секции с пустым `Name` (голый шаблон умолчаний) записями не становятся.
pub fn parse_snd(text: &str) -> Vec<SndEntry> {
    let mut templates: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut out = Vec::new();

    let mut in_section = false;
    let mut declared: Option<String> = None;
    let mut refkey: Option<String> = None;
    let mut fields: HashMap<String, String> = HashMap::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(pos) = line.find("section.begin") {
            in_section = true;
            declared = None;
            refkey = None;
            fields.clear();
            // `<имя> : section.begin` — объявление шаблона.
            let head = line[..pos].trim().trim_end_matches(':').trim();
            if !head.is_empty() {
                declared = Some(head.to_string());
            }
            // `section.begin {refkey=<имя>}` — наследование шаблона.
            if let Some(brace) = line[pos..].find("refkey") {
                let rest = &line[pos + brace + "refkey".len()..];
                let val = rest
                    .trim_start()
                    .trim_start_matches('=')
                    .trim_start()
                    .trim_end_matches('}')
                    .split(['}', ' '])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !val.is_empty() {
                    refkey = Some(val.to_string());
                }
            }
            continue;
        }
        if line.starts_with("section.end") {
            if !in_section {
                continue;
            }
            in_section = false;
            // Эффективные поля: шаблон-родитель + собственные переопределения.
            let mut merged = refkey
                .as_ref()
                .and_then(|k| templates.get(k).cloned())
                .unwrap_or_default();
            for (k, v) in &fields {
                merged.insert(k.clone(), v.clone());
            }
            if let Some(name) = &declared {
                templates.insert(name.clone(), merged.clone());
            }
            let name = merged.get("Name").map(|s| s.trim()).unwrap_or("");
            if !name.is_empty() {
                out.push(SndEntry {
                    name: name.to_string(),
                    file: merged.get("Path").map(|p| base_name(p)).unwrap_or_default(),
                    priority: num(&merged, "DefPriority", 100.0),
                    volume: num(&merged, "DefVolume", 1.0),
                    min_distance: num(&merged, "DefMinDistance", 1.0),
                    max_distance: num(&merged, "DefMaxDistance", 100.0),
                    group: merged
                        .get("VolumeGroup")
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default(),
                });
            }
            continue;
        }
        if in_section {
            if let Some(eq) = line.find('=') {
                let key = line[..eq].trim().to_string();
                let val = line[eq + 1..].trim().to_string();
                fields.insert(key, val);
            }
        }
    }
    out
}

/// Прочитать `.snd` с диска (cp1251/CRLF; относящиеся к делу поля — ASCII,
/// поэтому lossy-декод безопасен, а битые байты комментариев не роняют разбор).
pub fn load_snd(path: &Path) -> std::io::Result<Vec<SndEntry>> {
    let bytes = fs::read(path)?;
    Ok(parse_snd(&String::from_utf8_lossy(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
sound : section.begin
   Name =
   Path =
   DefPriority = 100
   DefVolume = 1
   DefMinDistance = 1
   DefMaxDistance = 100
   VolumeGroup=svgSFX
section.end
section.begin {refkey=sound}
   Name = musket1
   Path = .\\data\\sounds\\units\\musket1.ogg
   DefPriority = 1000
section.end
section.begin {refkey=sound}
   Name = arrow1
   Path = .\\data\\sounds\\units\\arrow1.ogg
   DefVolume = 0.15
section.end
";

    #[test]
    fn inherits_defaults_and_overrides() {
        let e = parse_snd(SAMPLE);
        // Голый шаблон умолчаний (пустой Name) записью не становится.
        assert_eq!(e.len(), 2, "{e:?}");
        let musket = &e[0];
        assert_eq!(musket.name, "musket1");
        assert_eq!(musket.file, "musket1.ogg");
        assert_eq!(musket.priority, 1000.0, "переопределён приоритет");
        assert_eq!(musket.volume, 1.0, "громкость унаследована от умолчаний");
        assert_eq!(musket.group, "svgSFX", "группа унаследована");
        assert_eq!(musket.max_distance, 100.0);

        let arrow = &e[1];
        assert_eq!(arrow.volume, 0.15, "стрела тише — своё значение");
        assert_eq!(arrow.priority, 100.0, "приоритет остался умолчанием");
    }

    /// Заголовочная секция музыки — одновременно шаблон И запись (`alg`),
    /// потомки наследуют её приоритет 100000 и группу svgMusic.
    #[test]
    fn music_header_is_also_a_record() {
        let text = "\
music : section.begin
   Name = alg
   Path = .\\data\\sounds\\ambient\\alg.ogg
   DefPriority = 100000
   VolumeGroup = svgMusic
section.end
section.begin {refkey=music}
   Name = fra
   Path = .\\data\\sounds\\ambient\\fra.ogg
section.end
";
        let e = parse_snd(text);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].name, "alg");
        assert_eq!(e[0].priority, 100000.0);
        assert_eq!(e[1].name, "fra");
        assert_eq!(e[1].priority, 100000.0, "унаследовано от music");
        assert_eq!(e[1].group, "svgMusic");
    }

    /// Разбор реального `units.snd` из копии игры (пропуск без копии).
    #[test]
    fn real_units_snd() {
        let Ok(gd) = crate::find_game_dir(None) else {
            eprintln!("нет копии игры — пропуск");
            return;
        };
        let path = gd
            .join("data")
            .join("sounds")
            .join("units")
            .join("units.snd");
        let e = load_snd(&path).expect("units.snd читается");
        let by = |n: &str| e.iter().find(|s| s.name == n);
        // Контрольные числа из sounds.md §4/§5.
        let m1 = by("musket1").expect("musket1 есть");
        assert_eq!(m1.priority, 1000.0, "musket1 приоритет 1000 (units.snd:20)");
        assert_eq!(m1.file, "musket1.ogg");
        assert_eq!(by("arrow1").expect("arrow1").volume, 0.15, "arrow 0.15");
        assert_eq!(by("sabre1").expect("sabre1").volume, 0.3, "sabre 0.3");
        assert_eq!(
            by("workconstruct1").expect("workconstruct1").volume,
            0.2,
            "workconstruct 0.2"
        );
        assert!(e.len() > 200, "248 записей в units.snd, нашли {}", e.len());
    }
}
