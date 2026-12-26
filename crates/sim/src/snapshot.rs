//! Снапшот мира и state-hash — фундамент реджойна, сейвов, реплеев и
//! детекции десинка. Инвариант (проверяется тестом): load(save(w)) шагает
//! бит-в-бит так же, как w.

use crate::world::World;

/// Ошибки кодека снапшота.
#[derive(Debug)]
pub enum SnapshotError {
    Encode(String),
    Decode(String),
}

impl std::fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SnapshotError::Encode(e) => write!(f, "snapshot encode: {e}"),
            SnapshotError::Decode(e) => write!(f, "snapshot decode: {e}"),
        }
    }
}

impl std::error::Error for SnapshotError {}

fn config() -> impl bincode::config::Config {
    bincode::config::standard()
}

pub fn save(world: &World) -> Result<Vec<u8>, SnapshotError> {
    bincode::serde::encode_to_vec(world, config()).map_err(|e| SnapshotError::Encode(e.to_string()))
}

pub fn load(bytes: &[u8]) -> Result<World, SnapshotError> {
    let (world, _len) = bincode::serde::decode_from_slice(bytes, config())
        .map_err(|e| SnapshotError::Decode(e.to_string()))?;
    Ok(world)
}

/// Хэш состояния = xxh3 от канонического снапшота. Дёшево и однозначно:
/// что в снапшоте, то и в хэше — новые поля мира попадают в оба автоматически.
pub fn state_hash(world: &World) -> u64 {
    let bytes = save(world).expect("сериализация мира не должна падать");
    xxhash_rust::xxh3::xxh3_64(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decor::DecorObject, scenario, Replay};
    use data::patterns::{StampMatrix, HEIGHT_ONE_BITS as ONE};

    #[test]
    fn stamp_matrices_survive_replay_and_snapshot_and_affect_hash() {
        let mut replay = scenario::gathering(1, 2, 42);
        let matrix = StampMatrix {
            scaling: [ONE / 2, ONE / 3, ONE / 4],
            direction: [0, ONE, 0],
            up: [0, 0, -ONE],
        };
        replay.nodes[0].matrix = Some(matrix);
        replay.decor.push(DecorObject {
            matrix: Some(StampMatrix {
                up: [ONE, 0, 0],
                ..matrix
            }),
            art: data::patterns::art_index("terrainmesh4"),
            pos: replay.nodes[1].pos,
        });
        let decoded = Replay::decode(&replay.encode().unwrap()).unwrap();
        assert_eq!(replay.nodes, decoded.nodes);
        assert_eq!(replay.decor, decoded.decor);
        let mut world = decoded.world();
        let mut restored = load(&save(&world).unwrap()).unwrap();
        assert_eq!(restored.nodes[0].matrix, Some(matrix));
        assert_eq!(restored.decor, replay.decor);
        let hash = state_hash(&world);
        assert_eq!(hash, state_hash(&restored));
        restored.step(&[]);
        world.step(&[]);
        let hash = state_hash(&world);
        assert_eq!(hash, state_hash(&restored));
        restored.nodes[0].matrix.as_mut().unwrap().scaling[2] += 1;
        assert_ne!(hash, state_hash(&restored));
        restored.nodes[0].matrix = Some(matrix);
        restored
            .decor
            .last_mut()
            .unwrap()
            .matrix
            .as_mut()
            .unwrap()
            .up[0] -= 1;
        assert_ne!(hash, state_hash(&restored));
    }

    #[test]
    fn old_replay_version_rejected_before_decoding_changed_nodes() {
        let old = crate::replay::REPLAY_VERSION - 1;
        let header = bincode::serde::encode_to_vec(old, config()).unwrap();
        let err = Replay::decode(&header).unwrap_err();
        assert!(err.to_string().contains(&format!("версия реплея {old}")));
    }
}
