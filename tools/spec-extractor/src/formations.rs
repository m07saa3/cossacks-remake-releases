//! Разбор `data/game/var/formations.cfg` — фигурные маски строёв.
//!
//! Формат — тот же «секция/структура», что у `startingsettings.cfg`, поэтому
//! дерево строит [`crate::starting::parse_tree`]; здесь только смысл записей.
//! Разбор один в один повторяет `lib/init.script:7-81`:
//!
//! ```text
//! formations : section.begin
//!    [*] : struct.begin
//!       id = LINE36
//!       symmetry = 1
//!       bonusdamage = 2
//!       bonusshield = 2
//!       bonusdamagehold = 7
//!       bonusshieldhold = 7
//!       mask : struct.begin
//!          [*] = ******************
//!          ...
//!       struct.end
//!    struct.end
//! section.end
//! ```
//!
//! Алфавит ячейки — ровно три символа (`init.script:56-75`): `*` — место
//! рядового, `O` — место офицера или барабанщика (в `countunits` НЕ входит),
//! любой другой (в файле всегда `.`) — пусто. Строки маски хранятся как есть:
//! разбор символов — забота [`data::formation`], чтобы правило жило в одном
//! месте и у сгенерированной таблицы, и у сырого RON.
//!
//! Порядок записей = индекс `gFormation[i]` (`init.script:38-41`), но по
//! номеру на строй не ссылается никто: поиск всегда по `sid`
//! (`_misc_GetFormationIndexBySID`, `misc.script:1755-1767`).

use crate::starting::{parse_tree, Block, Node};
use data::formation::{FormationDb, FormationRec};
use std::path::Path;

/// Первое значение по ключу (регистронезависимо).
fn value<'a>(b: &'a Block, key: &str) -> Option<&'a str> {
    b.entries.iter().find_map(|(k, n)| match n {
        Node::Value(v) if k.eq_ignore_ascii_case(key) => Some(v.as_str()),
        _ => None,
    })
}

/// Целое по ключу; нет ключа или мусор — 0, как у
/// `ParserGetIntValueByKeyByHandle`.
fn int(b: &Block, key: &str) -> i32 {
    value(b, key)
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

fn record(b: &Block) -> FormationRec {
    let mask = b
        .entries
        .iter()
        .find_map(|(k, n)| match n {
            Node::Block(m) if k.eq_ignore_ascii_case("mask") => Some(m),
            _ => None,
        })
        .map(|m| {
            m.entries
                .iter()
                .filter_map(|(_, n)| match n {
                    Node::Value(v) => Some(v.clone()),
                    Node::Block(_) => None,
                })
                .collect()
        })
        .unwrap_or_default();
    FormationRec {
        sid: value(b, "id").unwrap_or_default().to_string(),
        symmetry: int(b, "symmetry"),
        bonus: [
            int(b, "bonusdamage"),
            int(b, "bonusshield"),
            int(b, "bonusdamagehold"),
            int(b, "bonusshieldhold"),
        ],
        mask,
    }
}

/// Разбор текста файла: секция `formations` → записи `[*]`.
pub fn parse(src: &str) -> FormationDb {
    let root = parse_tree(src);
    let section = root
        .entries
        .iter()
        .find_map(|(k, n)| match n {
            Node::Block(b) if k.eq_ignore_ascii_case("formations") => Some(b.clone()),
            _ => None,
        })
        .unwrap_or(root);
    FormationDb {
        formations: section
            .entries
            .iter()
            .filter_map(|(_, n)| match n {
                Node::Block(b) => Some(record(b)),
                Node::Value(_) => None,
            })
            .collect(),
    }
}

/// Чтение из Steam-копии. Файла нет — пустая база (экстрактор обязан работать
/// и на урезанной копии).
pub fn read(game_dir: &Path) -> FormationDb {
    // gc_filepath_formations = '.\data\game\var\formations.cfg'
    // (dmscript.global:1352). Файл ASCII в cp1251-обёртке: масок с кириллицей
    // в нём нет, поэтому lossy-декодирование ничего не портит.
    let path = game_dir
        .join("data")
        .join("game")
        .join("var")
        .join("formations.cfg");
    match std::fs::read(&path) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        Err(_) => FormationDb::default(),
    }
}

/// Генерация таблицы `crates/data/src/formation_table.rs` — того самого
/// «продукта», который попадает в git и работает без Steam-копии.
///
/// Кодогенерация, а не чтение файла в рантайме, по двум причинам: ядру нельзя
/// ни I/O, ни разбора текста при каждом построении, а `extracted/` в git не
/// идёт (см. `.gitignore`), значит без таблицы голдены не воспроизводились бы
/// на машине без игры.
pub fn emit_rust(db: &FormationDb) -> String {
    let mut out = String::new();
    out.push_str(
        "//! СГЕНЕРИРОВАННЫЙ ФАЙЛ — не править руками.\n\
         //!\n\
         //! Источник: `data/game/var/formations.cfg` Steam-копии Cossacks 3,\n\
         //! генератор: `cargo run -p spec-extractor -- --formations-rs`.\n\
         //! Порядок записей — порядок файла (`init.script:38-41`).\n\
         //! Смысл полей и разбор маски — [`super::formation`].\n\n\
         use super::formation::FormationDef;\n\n",
    );
    out.push_str(&format!(
        "/// Все {} записей файла в порядке объявления.\n",
        db.formations.len()
    ));
    out.push_str("pub(super) const TABLE: &[FormationDef] = &[\n");
    for f in &db.formations {
        out.push_str("    FormationDef {\n");
        out.push_str(&format!("        sid: {:?},\n", f.sid));
        out.push_str(&format!("        symmetry: {},\n", f.symmetry));
        out.push_str(&format!(
            "        bonus: [{}, {}, {}, {}],\n",
            f.bonus[0], f.bonus[1], f.bonus[2], f.bonus[3]
        ));
        out.push_str("        mask: &[\n");
        for row in &f.mask {
            out.push_str(&format!("            {row:?},\n"));
        }
        out.push_str("        ],\n");
        out.push_str("    },\n");
    }
    out.push_str("];\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кусок реального файла: `KARE15` (formations.cfg:1519-1531) и
    /// `LINE2` (formations.cfg:1807-1817) — маска с офицерами и маска без.
    const SAMPLE: &str = r#"
formations : section.begin
   [*] : struct.begin
      id = KARE15
      symmetry = 0
      bonusdamage = 2
      bonusshield = 2
      bonusdamagehold = 7
      bonusshieldhold = 7
      mask : struct.begin
         [*] = *****
         [*] = *O.**
         [*] = *.O.*
         [*] = *****
      struct.end
   struct.end
   [*] : struct.begin
      id = LINE2
      symmetry = 1
      bonusdamage = 0
      bonusshield = 0
      bonusdamagehold = 0
      bonusshieldhold = 0
      mask : struct.begin
         [*] = *..*
      struct.end
   struct.end
section.end
"#;

    #[test]
    fn parses_masks_and_bonuses() {
        let db = parse(SAMPLE);
        assert_eq!(db.formations.len(), 2);
        let k = &db.formations[0];
        assert_eq!(k.sid, "KARE15");
        assert_eq!(k.symmetry, 0);
        assert_eq!(k.bonus, [2, 2, 7, 7]);
        assert_eq!(k.mask, vec!["*****", "*O.**", "*.O.*", "*****"]);
        // Разбор символов — на стороне data::formation, но проверить связку
        // «строки файла → числа init.script» надо здесь.
        assert_eq!(k.count_units(), 15, "'O' в countunits не входит");
        assert_eq!(k.count_officers(), 2);
        assert_eq!((k.width(), k.height()), (5, 4));

        let l = &db.formations[1];
        assert_eq!(l.count_units(), 2, "'*..*' — два места");
        assert_eq!(l.bonus, [0; 4]);
    }

    /// Сгенерированный текст компилируется как есть — проверяем хотя бы
    /// форму: заголовок, число записей, экранированные строки маски.
    #[test]
    fn emits_rust_table() {
        let src = emit_rust(&parse(SAMPLE));
        assert!(src.contains("pub(super) const TABLE: &[FormationDef] = &["));
        assert!(src.contains("sid: \"KARE15\""));
        assert!(src.contains("\"*O.**\""));
        assert_eq!(src.matches("FormationDef {").count(), 2);
    }
}
