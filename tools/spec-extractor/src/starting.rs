//! Разбор `data/game/var/startingsettings.cfg` — наборы стартовой расстановки.
//!
//! Формат тот же, что у `objcustom.cfg`: блоки `<имя> : struct.begin` …
//! `struct.end`, повторяющиеся элементы под ключом `[*]`, листья `ключ =
//! значение`. Отличие одно: значения масок содержат точки и буквы, поэтому
//! после `=` берётся вся строка целиком (только с обрезкой пробелов).
//!
//! ```text
//! startingsettings : section.begin
//!    [*] : struct.begin
//!       startid = 1
//!       dataversionmin = 60
//!       dataversionmax = 1000
//!       addresources : struct.begin
//!          food = 1000
//!          …
//!       struct.end
//!       countries : struct.begin
//!          [*] : struct.begin
//!             allowedcountries : struct.begin
//!                [*] = aus
//!             struct.end
//!             legends : struct.begin
//!                [*] : struct.begin
//!                   key = X
//!                   role = 1
//!                   countrysid =
//!                   basename =
//!                struct.end
//!             struct.end
//!             mask : struct.begin
//!                [*] = ..........PPPPPP..XXXXXX..
//!             struct.end
//!          struct.end
//!       struct.end
//!    struct.end
//! section.end
//! ```
//!
//! Записи файла сохраняются ВСЕ, включая шаблон `startid = -1` и обе версии
//! наборов 1..4 (`[0..59]` и `[60..1000]`): отбор по `dataversion` — дело
//! потребителя (`data::starting::StartingDb::select`), потому что в реплее
//! версия своя (`gRecordGeneratorVersion`, dogenerate.inc:234-238).

use data::starting::{StartGroup, StartLegend, StartSetting, StartingDb, NUM_RES};
use std::path::Path;

/// Узел дерева cfg: либо лист-значение, либо блок с упорядоченными записями
/// (ключи повторяются — `[*]`, поэтому не карта, а вектор пар).
#[derive(Clone, Debug, Default)]
pub struct Block {
    pub entries: Vec<(String, Node)>,
}

#[derive(Clone, Debug)]
pub enum Node {
    Value(String),
    Block(Block),
}

impl Block {
    /// Первое значение по ключу (регистронезависимо).
    fn value(&self, key: &str) -> Option<&str> {
        self.entries.iter().find_map(|(k, n)| match n {
            Node::Value(v) if k.eq_ignore_ascii_case(key) => Some(v.as_str()),
            _ => None,
        })
    }

    /// Целое по ключу; нет ключа или мусор — 0, как у
    /// `ParserGetIntValueByKeyByHandle` (отсутствующий ключ даёт 0).
    fn int(&self, key: &str) -> i64 {
        self.value(key)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(0)
    }

    /// Первый вложенный блок по ключу.
    fn block(&self, key: &str) -> Option<&Block> {
        self.entries.iter().find_map(|(k, n)| match n {
            Node::Block(b) if k.eq_ignore_ascii_case(key) => Some(b),
            _ => None,
        })
    }

    /// Все значения элементов `[*]` в порядке объявления.
    fn items(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter_map(|(_, n)| match n {
                Node::Value(v) => Some(v.as_str()),
                Node::Block(_) => None,
            })
            .collect()
    }

    /// Все вложенные блоки в порядке объявления (элементы `[*]`).
    fn sub_blocks(&self) -> Vec<&Block> {
        self.entries
            .iter()
            .filter_map(|(_, n)| match n {
                Node::Block(b) => Some(b),
                Node::Value(_) => None,
            })
            .collect()
    }
}

/// Разбор текста cfg в дерево. Незакрытые блоки закрываются концом файла:
/// файл игры корректен, а падать на чужом моде нам незачем.
pub fn parse_tree(src: &str) -> Block {
    let mut stack: Vec<(String, Block)> = vec![(String::new(), Block::default())];
    for line in src.lines() {
        let t = strip_comment(line);
        if t.is_empty() {
            continue;
        }
        if t.eq_ignore_ascii_case("section.end") {
            continue;
        }
        if t.eq_ignore_ascii_case("struct.end") {
            if stack.len() > 1 {
                let (name, block) = stack.pop().expect("глубина проверена");
                stack
                    .last_mut()
                    .expect("корень не снимается")
                    .1
                    .entries
                    .push((name, Node::Block(block)));
            }
            continue;
        }
        if let Some(head) = t
            .strip_suffix("struct.begin")
            .or_else(|| t.strip_suffix("section.begin"))
        {
            let name = head.trim().trim_end_matches(':').trim().to_string();
            stack.push((name, Block::default()));
            continue;
        }
        if let Some((key, value)) = t.split_once('=') {
            stack
                .last_mut()
                .expect("корень не снимается")
                .1
                .entries
                .push((
                    key.trim().to_string(),
                    Node::Value(value.trim().to_string()),
                ));
        }
    }
    // Незакрытые блоки схлопываем снизу вверх.
    while stack.len() > 1 {
        let (name, block) = stack.pop().expect("глубина проверена");
        stack
            .last_mut()
            .expect("корень не снимается")
            .1
            .entries
            .push((name, Node::Block(block)));
    }
    stack.pop().expect("корень есть всегда").1
}

/// Комментарии `//` и обрезка. В масках `//` не встречается (только точки и
/// буквы легенды), в значениях ключей — тоже: комментарии стоят отдельными
/// строками.
fn strip_comment(line: &str) -> &str {
    let t = line.trim();
    match t.find("//") {
        Some(i) => t[..i].trim(),
        None => t,
    }
}

/// `addresources` блока: порядок — food, wood, stone, gold, iron, coal
/// (`gc_resource_type_*` 1..6, dmscript.global:791-797). Нет блока — нули.
fn add_resources(parent: &Block) -> [i64; NUM_RES] {
    let mut out = [0i64; NUM_RES];
    let Some(b) = parent.block("addresources") else {
        return out;
    };
    for (slot, key) in out
        .iter_mut()
        .zip(["food", "wood", "stone", "gold", "iron", "coal"])
    {
        *slot = b.int(key);
    }
    out
}

fn legend(b: &Block) -> StartLegend {
    StartLegend {
        key: b.value("key").unwrap_or_default().to_string(),
        role: b.int("role"),
        countrysid: b
            .value("countrysid")
            .unwrap_or_default()
            .to_ascii_lowercase(),
        basename: b.value("basename").unwrap_or_default().to_ascii_lowercase(),
    }
}

fn group(b: &Block) -> StartGroup {
    StartGroup {
        allowed: b
            .block("allowedcountries")
            .map(|a| a.items().iter().map(|s| s.to_ascii_lowercase()).collect())
            .unwrap_or_default(),
        add_resources: add_resources(b),
        legends: b
            .block("legends")
            .map(|l| l.sub_blocks().iter().map(|e| legend(e)).collect())
            .unwrap_or_default(),
        mask: b
            .block("mask")
            .map(|m| m.items().iter().map(|s| s.to_string()).collect())
            .unwrap_or_default(),
    }
}

fn setting(b: &Block) -> StartSetting {
    StartSetting {
        startid: b.int("startid"),
        dataversionmin: b.int("dataversionmin"),
        dataversionmax: b.int("dataversionmax"),
        add_resources: add_resources(b),
        countries: b
            .block("countries")
            .map(|c| c.sub_blocks().iter().map(|g| group(g)).collect())
            .unwrap_or_default(),
    }
}

/// Разбор всего файла: секция `startingsettings` → записи `[*]`.
pub fn parse(src: &str) -> StartingDb {
    let root = parse_tree(src);
    let section = root
        .block("startingsettings")
        .cloned()
        .unwrap_or_else(|| root.clone());
    StartingDb {
        settings: section.sub_blocks().iter().map(|b| setting(b)).collect(),
    }
}

/// Чтение из Steam-копии. Файла нет — пустая база (экстрактор обязан
/// работать и на урезанной копии, как в `objcustom`).
pub fn read(game_dir: &Path) -> StartingDb {
    let path = game_dir
        .join("data")
        .join("game")
        .join("var")
        .join("startingsettings.cfg");
    match std::fs::read(&path) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        Err(_) => StartingDb::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кусок реального файла: набор 1 «Армия», группа «все, кроме ukr»
    /// (startingsettings.cfg:185-268, сокращённый список стран и маска).
    const SAMPLE: &str = r#"
startingsettings : section.begin
   //startid
   [*] : struct.begin
      // example
      startid = -1
   struct.end
   [*] : struct.begin
      //gc_mapsettings_startingunits_default
      startid = 0
   struct.end
   [*] : struct.begin
      //gc_mapsettings_startingunits_armysmall
      startid = 1
      dataversionmin = 60
      dataversionmax = 1000
      addresources : struct.begin
         food = 1000
         wood = 0
         stone = 0
         gold = 0
         iron = 0
         coal = 0
      struct.end
      countries : struct.begin
         [*] : struct.begin
            allowedcountries : struct.begin
               [*] = aus
               [*] = fra
            struct.end
            legends : struct.begin
               [*] : struct.begin
                  key = X
                  role = 1
                  countrysid =
                  basename =
               struct.end
               [*] : struct.begin
                  key = Q
                  role =
                  countrysid = mis
                  basename = misblg
               struct.end
            struct.end
            mask : struct.begin
               [*] = .Q....XXX.
               [*] = ......XXX.
            struct.end
         struct.end
         [*] : struct.begin
            allowedcountries : struct.begin
               [*] = ukr
            struct.end
            addresources : struct.begin
               gold = 1000
            struct.end
            mask : struct.begin
               [*] = ..XX..
            struct.end
         struct.end
      struct.end
   struct.end
section.end
"#;

    #[test]
    fn reads_settings_groups_legends_and_masks() {
        let db = parse(SAMPLE);
        assert_eq!(db.settings.len(), 3, "три записи, включая шаблон -1");
        let s = &db.settings[2];
        assert_eq!(s.startid, 1);
        assert_eq!((s.dataversionmin, s.dataversionmax), (60, 1000));
        assert_eq!(s.add_resources, [1000, 0, 0, 0, 0, 0]);
        assert_eq!(s.countries.len(), 2);

        let g = &s.countries[0];
        assert_eq!(g.allowed, vec!["aus", "fra"]);
        assert_eq!(g.legends.len(), 2);
        assert_eq!(g.legends[0].key, "X");
        assert_eq!(g.legends[0].role, 1);
        assert!(g.legends[0].countrysid.is_empty());
        assert!(g.legends[0].basename.is_empty());
        assert_eq!(g.legends[1].role, 0, "пустая роль читается нулём");
        assert_eq!(g.legends[1].countrysid, "mis");
        assert_eq!(g.legends[1].basename, "misblg");
        assert_eq!(g.mask, vec![".Q....XXX.".to_string(), "......XXX.".into()]);
        assert_eq!(g.add_resources, [0; NUM_RES], "у группы блока нет — нули");

        // Прибавка группы (в оригинале мёртвая, у нас живая) читается.
        assert_eq!(s.countries[1].add_resources, [0, 0, 0, 1000, 0, 0]);
    }

    #[test]
    fn version_window_selects_one_record() {
        let db = parse(SAMPLE);
        // startid 0: запись есть, окно нулевое — подходит всегда.
        assert!(db.select(0, 92).is_some());
        // startid 1 при 92 — запись с окном 60..1000.
        let s = db.select(1, 92).expect("набор 1 есть");
        assert_eq!(s.dataversionmin, 60);
        // При версии 50 окно не подходит и записи нет вовсе.
        assert!(db.select(1, 50).is_none());
    }

    #[test]
    fn group_lookup_is_by_country_sid() {
        let db = parse(SAMPLE);
        let s = db.select(1, 92).expect("набор 1 есть");
        assert_eq!(
            s.group_for("fra").expect("fra в первой группе").mask.len(),
            2
        );
        assert_eq!(s.group_for("ukr").expect("ukr во второй").mask.len(), 1);
        assert!(s.group_for("tur").is_none(), "tur нет ни в одной группе");
    }
}
