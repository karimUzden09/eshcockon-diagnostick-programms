//! Identity-H keeps the original TrueType glyph IDs. A ToUnicode map makes
//! Cyrillic searchable even on computers without the Ubuntu font installed.
use epaint_default_fonts::UBUNTU_LIGHT;
use flate2::{Compression, write::ZlibEncoder};
use pdf_writer::{
    Content, Filter, Finish, Name, Pdf, Rect, Ref, Str,
    types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap},
};
use std::{collections::BTreeMap, io::Write};
use ttf_parser::{Face, GlyphId};

pub const FONT: Ref = Ref::new(3);
pub const RESOURCE: Name = Name(b"F");
pub struct Font {
    face: Face<'static>,
    used: BTreeMap<u16, char>,
}

pub fn deflate(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(bytes)
        .and_then(|_| z.finish())
        .map_err(|e| e.to_string())
}

impl Font {
    pub fn new() -> Result<Self, String> {
        let face = Face::parse(UBUNTU_LIGHT, 0).map_err(|e| e.to_string())?;
        Ok(Self {
            face,
            used: BTreeMap::new(),
        })
    }
    fn width(&self, id: GlyphId) -> f32 {
        self.face.glyph_hor_advance(id).unwrap_or_default() as f32 / self.face.units_per_em() as f32
    }
    pub fn measure(&self, text: &str, size: f32) -> f32 {
        size * text
            .chars()
            .filter_map(|ch| self.face.glyph_index(ch))
            .map(|g| self.width(g))
            .sum::<f32>()
    }
    pub fn draw(
        &mut self,
        c: &mut Content,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
    ) -> Result<(), String> {
        let mut bytes = Vec::with_capacity(text.len() * 2);
        for ch in text.chars() {
            let id = self
                .face
                .glyph_index(ch)
                .ok_or_else(|| format!("В шрифте PDF отсутствует символ «{ch}»"))?
                .0;
            self.used.insert(id, ch);
            bytes.extend(id.to_be_bytes());
        }
        c.begin_text()
            .set_font(RESOURCE, size)
            .next_line(x, y)
            .show(Str(&bytes))
            .end_text();
        Ok(())
    }
    pub fn embed(&self, pdf: &mut Pdf) -> Result<(), String> {
        let (cid, desc, file, unicode) = (Ref::new(4), Ref::new(5), Ref::new(6), Ref::new(7));
        let name = Name(b"Ubuntu-Light");
        let system = SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        };
        pdf.type0_font(FONT)
            .base_font(name)
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid)
            .to_unicode(unicode);
        let mut f = pdf.cid_font(cid);
        f.base_font(name)
            .subtype(CidFontType::Type2)
            .system_info(system)
            .font_descriptor(desc)
            .cid_to_gid_map_predefined(Name(b"Identity"));
        let mut cmap = UnicodeCmap::new(Name(b"Ubuntu-UCS"), system);
        let mut widths = f.widths();
        for (&id, &ch) in &self.used {
            widths.same(id, id, 1000. * self.width(GlyphId(id)));
            cmap.pair(id, ch);
        }
        widths.finish();
        f.finish();
        pdf.cmap(unicode, &cmap.finish());
        let scale = |v: i16| v as f32 * 1000. / self.face.units_per_em() as f32;
        let b = self.face.global_bounding_box();
        pdf.font_descriptor(desc)
            .name(name)
            .flags(FontFlags::SYMBOLIC)
            .bbox(Rect::new(
                scale(b.x_min),
                scale(b.y_min),
                scale(b.x_max),
                scale(b.y_max),
            ))
            .ascent(scale(self.face.ascender()))
            .descent(scale(self.face.descender()))
            .italic_angle(0.)
            .cap_height(scale(
                self.face.capital_height().unwrap_or(self.face.ascender()),
            ))
            .stem_v(70.)
            .font_file2(file);
        pdf.stream(file, &deflate(UBUNTU_LIGHT)?)
            .filter(Filter::FlateDecode)
            .pair(Name(b"Length1"), UBUNTU_LIGHT.len() as i32);
        Ok(())
    }
}
