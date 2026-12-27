//! Показания камеры тестового боя после Update, независимо от захвата экрана.

use bevy::{
    prelude::*,
    window::{PrimaryWindow, WindowMode},
};

use crate::{camera::CamRig, game::NetRes, pause::PauseRes};

pub(super) fn install(app: &mut App) {
    if std::env::var("CR_EDGE_TRACE").as_deref() == Ok("1")
        && std::env::var("CR_LOOPBACK_ONLY").as_deref() == Ok("1")
        && crate::parse_args(std::env::args().skip(1)).is_ok_and(|a| a.test_battle)
    {
        app.add_systems(Last, sample);
    }
}

fn sample(
    rig: Option<Res<CamRig>>,
    pause: Option<Res<PauseRes>>,
    net: Option<Res<NetRes>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut frame: Local<u64>,
) {
    let (Some(rig), Some(pause), Some(net), Ok(window)) = (rig, pause, net, windows.single())
    else {
        return;
    };
    let Some(world) = net.world() else {
        return;
    };
    let mode = match window.mode {
        WindowMode::Windowed => "window",
        WindowMode::BorderlessFullscreen(_) => "borderless",
        WindowMode::Fullscreen(..) => "fullscreen",
    };
    let cursor = window.physical_cursor_position().unwrap_or(Vec2::NAN);
    *frame += 1;
    println!(
        "CR_EDGE_TRACE {} {mode} {} {} {} {} {} {} {} {} {} {}",
        *frame,
        window.physical_width(),
        window.physical_height(),
        world.map.width(),
        world.map.height(),
        u8::from(window.focused),
        u8::from(pause.open),
        cursor.x,
        cursor.y,
        rig.focus.x,
        rig.focus.y,
    );
}
