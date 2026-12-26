//! Тесты подсказки клетки построек: экранное время, порядок и цвета строк
//! цены, рамка окна и маски `%style%`.

use super::tests_upgrades::{def, stand};
use super::*;

/// Экранное время `round(0.3809375 · buildtime)` (спека §9 п. 3):
/// собор 500 → 190, казарма 300 → 114, казарма 18в. 18000 → 6857.
#[test]
fn screen_time_matches_reference_frames() {
    assert_eq!(screen_build_time(500), 190);
    assert_eq!(screen_build_time(300), 114);
    assert_eq!(screen_build_time(18_000), 6857);
    assert_eq!(screen_build_time(0), 0);
}

/// Строка цен: порядок еда→дерево→камень→золото→железо→уголь, нулевые не
/// выводятся, нехватка красит ЧИСЛО в `FF0000`, время всегда `FFAA00`.
#[test]
fn price_line_colors_and_order() {
    let atlas = HudAtlasRes::default();
    let cost = [0, 3000, 3600, 0, 1500, 0];
    let rich = [9999, 9999, 9999, 9999, 9999, 9999];
    let (s, lack) = price_line(&atlas, &cost, &rich, 190);
    assert!(!lack);
    assert_eq!(
        s,
        "%color(FFFFFF)%Дерево: %color(FFAA00)%3000   %color(FFFFFF)%\
         %color(FFFFFF)%Камень: %color(FFAA00)%3600   %color(FFFFFF)%\
         %color(FFFFFF)%Железо: %color(FFAA00)%1500   %color(FFFFFF)%\
         %color(FFFFFF)%Время: %color(FFAA00)%190   %color(FFFFFF)%"
    );
    // Не хватает камня — красным становится ровно оно.
    let poor = [9999, 9999, 100, 9999, 9999, 9999];
    let (s, lack) = price_line(&atlas, &cost, &poor, 190);
    assert!(lack);
    assert!(s.contains("Камень: %color(FF0000)%3600"));
    assert!(s.contains("Дерево: %color(FFAA00)%3000"));
    assert!(s.contains("Время: %color(FFAA00)%190"), "время не краснеет");
    // Граница «цена = запас»: условие оригинала СТРОГОЕ
    // (`value > not gPlayer[..].res[j]`, `:1256`), поэтому ровно хватающий
    // ресурс остаётся оранжевым.
    let exact = [9999, 3000, 3600, 9999, 1500, 9999];
    let (s, lack) = price_line(&atlas, &cost, &exact, 190);
    assert!(!lack, "цена равна запасу — нехватки нет");
    assert!(s.contains("Камень: %color(FFAA00)%3600"));
    // На единицу меньше — уже красное.
    let short = [9999, 3000, 3599, 9999, 1500, 9999];
    let (s, lack) = price_line(&atlas, &cost, &short, 190);
    assert!(lack);
    assert!(s.contains("Камень: %color(FF0000)%3600"));
    // Бесплатная постройка: ни цен, ни времени (`:1274`).
    assert_eq!(
        price_line(&atlas, &[0; 6], &rich, 190),
        (String::new(), false)
    );
}

/// Рамка окна подсказки: боковые полосы висят на верхнем и нижнем
/// отступах (тянутся между углами), верхняя и нижняя — на боковых, углы
/// прижаты каждый к своему углу. Без обоих отступов полоса схлопнется в
/// нулевую высоту, и канта не будет видно.
#[test]
fn hint_edge_nodes_span_between_corners() {
    let l = hint_edge_node("left", 8.0, 8.0);
    assert_eq!(
        (l.left, l.top, l.bottom, l.width),
        (Val::Px(0.0), Val::Px(8.0), Val::Px(8.0), Val::Px(8.0))
    );
    assert_eq!(l.height, Val::Auto, "высота — от отступов, не задана");
    let r = hint_edge_node("right", 8.0, 8.0);
    assert_eq!(
        (r.right, r.top, r.bottom),
        (Val::Px(0.0), Val::Px(8.0), Val::Px(8.0))
    );
    let t = hint_edge_node("top", 8.0, 8.0);
    assert_eq!(
        (t.top, t.left, t.right, t.height),
        (Val::Px(0.0), Val::Px(8.0), Val::Px(8.0), Val::Px(8.0))
    );
    assert_eq!(t.width, Val::Auto);
    let b = hint_edge_node("bottom", 8.0, 8.0);
    assert_eq!(
        (b.bottom, b.left, b.right),
        (Val::Px(0.0), Val::Px(8.0), Val::Px(8.0))
    );
    for (part, left, top) in [
        ("corner_lt", true, true),
        ("corner_rt", false, true),
        ("corner_lb", true, false),
        ("corner_rb", false, false),
    ] {
        let c = hint_edge_node(part, 8.0, 8.0);
        assert_eq!((c.width, c.height), (Val::Px(8.0), Val::Px(8.0)), "{part}");
        assert_eq!(c.left == Val::Px(0.0), left, "{part}: левый край");
        assert_eq!(c.top == Val::Px(0.0), top, "{part}: верхний край");
    }
}

/// Маска sid для хоткея (`country.script:138-148`).
#[test]
fn sid_mask_prefixes() {
    assert_eq!(sid_mask("eurbar"), "%nat%bar");
    assert_eq!(sid_mask("ausaca"), "%nat%aca");
    assert_eq!(sid_mask("eursto"), "%com%sto");
    assert_eq!(sid_mask("eurswa"), "%com%swa");
    assert_eq!(sid_mask("eurgol"), "%com%gol");
}

/// Склейка маски: заголовок serif17, цены serif13 через распорку из двух
/// переводов, описание serif12 через распорку из трёх; пустое описание не
/// добавляет ничего (`:1290-1303`).
#[test]
fn hint_mask_structure() {
    let m = hint_mask("Казарма 17в.", Some("B"), "ЦЕНЫ", "ОПИСАНИЕ");
    assert!(m.starts_with("%style(serif17)%%color(FFFFFF)%Казарма 17в. (B)\r\n"));
    assert!(m.contains("%style(spacer1)%\r\n\r\n%style(normal)%%style(serif13)%ЦЕНЫ"));
    assert!(m.contains(
        "%style(spacer1)%\r\n\r\n\r\n%style(normal)%%style(serif12)%%color(ACACAC)%ОПИСАНИЕ"
    ));
    let bare = hint_mask("Стена", None, "ЦЕНЫ", "");
    assert!(
        bare.starts_with("%style(serif17)%%color(FFFFFF)%Стена\r\n"),
        "без клавиши скобок нет: {bare}"
    );
    assert!(
        bare.ends_with("ЦЕНЫ"),
        "пустое описание ничего не добавляет"
    );
}

/// Блок требований: красный ЗАГОЛОВОК и белые элементы; список апгрейдов
/// ПЕРЕЗАПИСЫВАЕТ список зданий (баг оригинала, miscext2.script:207).
#[test]
fn requirements_text_header_red_and_upgrade_overwrites() {
    let atlas = HudAtlasRes::default();
    let (w, _) = stand(vec![def(0, "ausaca.1", 1, 0, 0)]);
    // Кузница (класс 1) не построена — требование не выполнено.
    let reqs = vec![sim::access::Requirement::building(1)];
    let t = requirements_text(&w, 0, &atlas, &reqs);
    assert_eq!(
        t,
        "%color(FF0000)%Требуются здания%color(FFFFFF)%\r\nausbla"
    );
    // Требование-апгрейд перезаписывает блок зданий целиком.
    let both = vec![
        sim::access::Requirement::building(1),
        sim::access::Requirement::upgrade("ausaca.1"),
    ];
    let t = requirements_text(&w, 0, &atlas, &both);
    assert_eq!(
        t, "%color(FF0000)%Требуются улучшения%color(FFFFFF)%\r\nausaca.1",
        "`:=` вместо `+=` — блок зданий пропадает"
    );
    // Выполненные требования блока не дают.
    let met = vec![sim::access::Requirement::building(0)]; // академия стоит
    assert_eq!(requirements_text(&w, 0, &atlas, &met), "");
}
