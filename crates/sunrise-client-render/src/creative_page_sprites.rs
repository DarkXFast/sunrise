//! The creative screen's page arrows: a 10x12 button per direction and state.

macro_rules! art {
    ($name:literal) => {
        (
            concat!("sunrise:gui/", $name),
            include_bytes!(concat!(
                "../../sunrise-client/assets/sunrise/textures/gui/",
                $name,
                ".png"
            )),
        )
    };
}

const SPRITES: [(&str, &[u8]); 6] = [
    art!("creative_page_previous"),
    art!("creative_page_previous_highlighted"),
    art!("creative_page_previous_disabled"),
    art!("creative_page_next"),
    art!("creative_page_next_highlighted"),
    art!("creative_page_next_disabled"),
];

/// The arrows as the HUD atlas takes images.
pub fn images() -> impl Iterator<Item = (String, u32, u32, Vec<u8>)> {
    SPRITES.iter().map(|(name, png)| {
        let (width, height, rgba) = crate::hud::decode_bytes(png).expect("a page arrow is PNG");
        ((*name).to_owned(), width, height, rgba)
    })
}
