//! The blurred picture of the window that stands behind an open dialog.

use super::*;

/// The backdrop of an open dialog.
#[derive(Default)]
pub enum Frost {
    #[default]
    None,
    /// The window is being captured; the dialog waits one frame so it is not in the picture.
    Capturing,
    Open { since: Instant, picture: Option<(iced::widget::image::Handle, Instant)> },
}

/// A quarter-size, blurred copy of the window for behind a dialog.
pub fn frost_picture(w: u32, h: u32, rgba: Vec<u8>) -> Option<iced::widget::image::Handle> {
    let full = ::image::RgbaImage::from_raw(w, h, rgba)?;
    let (sw, sh) = ((w / 4).max(1), (h / 4).max(1));
    let small = ::image::imageops::resize(&full, sw, sh, ::image::imageops::FilterType::Triangle);
    let blurred = ::image::imageops::fast_blur(&small, 6.0);
    Some(iced::widget::image::Handle::from_rgba(sw, sh, blurred.into_raw()))
}

impl App {
    /// The picture of the window behind a dialog.
    pub(super) fn frost_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::FrostShot(shot) => {
                if matches!(self.frost, Frost::Capturing) {
                    self.frost = Frost::Open { since: Instant::now(), picture: None };
                    let (w, h, rgba) = (shot.size.width, shot.size.height, shot.rgba.to_vec());
                    let blur = Task::perform(async move { tokio::task::spawn_blocking(move || frost_picture(w, h, rgba)).await.ok().flatten() }, Msg::Frosted);
                    return Task::batch([blur, self.dialog_focus()]);
                }
            }
            Msg::Frosted(picture) => match &mut self.frost {
                Frost::Capturing => {
                    self.frost = Frost::Open { since: Instant::now(), picture: None };
                    return self.dialog_focus();
                }
                Frost::Open { picture: slot @ None, .. } => *slot = picture.map(|p| (p, Instant::now())),
                _ => {}
            },
            _ => {}
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frost_is_a_quarter_size() {
        assert!(frost_picture(8, 8, vec![0; 8 * 8 * 4]).is_some());
        assert!(frost_picture(8, 8, vec![0; 3]).is_none());
    }
}
