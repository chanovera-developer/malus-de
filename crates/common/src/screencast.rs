//! El índice sólo es válido para la lista que recibió este selector.
use serde::{Deserialize, Serialize};

pub fn socket() -> std::path::PathBuf {
    crate::ipc::ipc_socket_path().with_file_name("malus-screencast.sock")
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Source {
    pub label: String,
    /// Dimensiones físicas. Las ventanas se miden al capturar el primer fotograma.
    pub monitor: Option<[i32; 2]>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Selection {
    pub index: usize,
    pub area: Option<[i32; 4]>,
}

impl Selection {
    pub fn region(&self, [width, height]: [i32; 2]) -> Option<[i32; 4]> {
        let [x, y, w, h] = self.area.unwrap_or([0, 0, width, height]);
        (x >= 0 && y >= 0 && w >= 2 && h >= 2
            && x.checked_add(w)? <= width && y.checked_add(h)? <= height)
            .then_some([x, y, w, h])
    }
}

#[test]
fn never_expand_or_shift_a_crop() {
    let valid = |area| Selection { index: 0, area }.region([640, 480]);
    assert_eq!(valid(None), Some([0, 0, 640, 480]));
    assert_eq!(valid(Some([320, 240, 320, 240])), Some([320, 240, 320, 240]));
    for rect in [[-1, 0, 3, 3], [0, 0, 0, 2], [1, 0, 640, 480], [1, 1, i32::MAX, 2]] {
        assert_eq!(valid(Some(rect)), None);
    }
}
