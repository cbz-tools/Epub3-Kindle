//! Project semantic book metadata into Kindle's legacy language code and EXTH fields.

use super::exth::ExthHeader;
use super::format::to_base32;
use super::resource::BinaryResourceGeometry;
use crate::book::Direction as TextDirection;
use crate::kindle::{
    KindleBook, KindlePageProgression as PageProgression, KindleWritingMode as WritingMode,
};

pub(super) fn build_exth(
    book: &KindleBook,
    geometry: &BinaryResourceGeometry,
    start_reading_offset: Option<u32>,
) -> ExthHeader {
    let mut exth = ExthHeader::default();
    if book.metadata.authors.is_empty() {
        if let Some(value) = &book.metadata.creator {
            exth.push_text(100, value);
        }
    } else {
        for value in &book.metadata.authors {
            exth.push_text(100, value);
        }
    }
    for value in &book.metadata.contributors {
        exth.push_text(108, value);
    }
    if let Some(value) = &book.metadata.publisher {
        exth.push_text(101, value);
    }
    if let Some(value) = &book.metadata.description {
        exth.push_text(103, value);
    }
    if let Some(value) = &book.metadata.title {
        exth.push_text(503, value);
    }
    if let Some(value) = &book.metadata.title_file_as {
        exth.push_text(508, value);
    }
    if let Some(value) = &book.metadata.creator_file_as {
        exth.push_text(517, value);
    }
    if let Some(value) = &book.metadata.publisher_file_as {
        exth.push_text(522, value);
    }
    // Preserve the source Package Document identifier separately from the
    // publication date. EXTH 112 is the MOBI source identifier field and
    // EXTH 106 carries EPUB dc:date; dcterms:modified remains in the semantic
    // IR for consumers that need last-modified metadata.
    if let Some(value) = &book.metadata.identifier {
        exth.push_text(112, value);
    }
    if let Some(value) = &book.metadata.publication_date {
        exth.push_text(106, value);
    }
    if let Some(value) = &book.metadata.language {
        exth.push_text(524, value);
    }
    exth.push_bytes(125, geometry.count.to_be_bytes());
    if let Some(start_reading_offset) = start_reading_offset {
        exth.push_bytes(116, start_reading_offset.to_be_bytes());
    }
    if let Some(cover_offset) = geometry.cover_offset {
        exth.push_bytes(201, cover_offset.to_be_bytes());
    }
    if let Some(thumbnail_offset) = geometry.thumbnail_offset {
        exth.push_bytes(202, thumbnail_offset.to_be_bytes());
        exth.push_text(129, format!("kindle:embed:{}", to_base32(thumbnail_offset)));
    }
    let writing_mode = book
        .metadata
        .primary_writing_mode
        .as_deref()
        .and_then(primary_writing_mode_value)
        .unwrap_or_else(|| writing_mode_value(book.layout.writing_mode, book.layout.direction));
    exth.push_text(525, writing_mode);
    exth.push_text(527, page_progression_value(book.layout.page_progression));
    if book.metadata.is_fixed_layout {
        exth.push_text(122, "true");
        if let Some(value) = book.metadata.book_type.as_deref().map(str::trim) {
            let value = if value.eq_ignore_ascii_case("comic") {
                Some("comic")
            } else if value.eq_ignore_ascii_case("children") {
                Some("children")
            } else {
                None
            };
            if let Some(value) = value {
                exth.push_text(123, value);
            }
        }
    }
    let orientation = if book.metadata.is_fixed_layout {
        book.metadata
            .orientation_lock
            .as_deref()
            .or(book.metadata.orientation.as_deref())
    } else {
        book.metadata.orientation.as_deref()
    };
    if let Some(value) = orientation {
        let value = if value.eq_ignore_ascii_case("auto") {
            "none"
        } else {
            value
        };
        exth.push_text(124, value);
    }
    if book.metadata.is_fixed_layout {
        if let Some(value) = &book.metadata.original_resolution {
            exth.push_text(126, value);
        }
    }
    exth
}

fn writing_mode_value(writing_mode: WritingMode, direction: TextDirection) -> &'static str {
    match writing_mode {
        WritingMode::HorizontalTb if direction == TextDirection::Rtl => "horizontal-rl",
        WritingMode::HorizontalTb => "horizontal-lr",
        WritingMode::HorizontalRl => "horizontal-rl",
        WritingMode::VerticalRl => "vertical-rl",
        WritingMode::VerticalLr => "vertical-lr",
    }
}

fn primary_writing_mode_value(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "horizontal-tb" | "horizontal-lr" => Some("horizontal-lr"),
        "horizontal-rl" => Some("horizontal-rl"),
        "vertical-rl" => Some("vertical-rl"),
        "vertical-lr" => Some("vertical-lr"),
        _ => None,
    }
}

fn page_progression_value(page_progression: PageProgression) -> &'static str {
    match page_progression {
        PageProgression::Default => "default",
        PageProgression::Ltr => "ltr",
        PageProgression::Rtl => "rtl",
    }
}

pub(super) fn language_code(language: &str) -> u32 {
    let mut subtags = language.trim().split(['-', '_']);
    let primary = subtags.next().unwrap_or_default().to_ascii_lowercase();
    let main = mobi_main_language_code(&primary).unwrap_or_default();
    if main == 0 {
        return 0;
    }

    // BCP 47 places extlangs and scripts before the region, then variants and
    // extensions after it. Stop at the first unrecognized subtag so extension
    // contents can never be mistaken for a region.
    let region = loop {
        let Some(subtag) = subtags.next() else {
            break "";
        };
        if subtag.len() == 4 && subtag.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            continue;
        }
        if subtag.len() == 3 && subtag.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            continue;
        }
        if (subtag.len() == 2 && subtag.bytes().all(|byte| byte.is_ascii_alphabetic()))
            || (subtag.len() == 3 && subtag.bytes().all(|byte| byte.is_ascii_digit()))
        {
            break subtag;
        }
        break "";
    };
    let region = region.to_ascii_uppercase();
    let dialect = mobi_dialect_code(&primary, &region).unwrap_or({
        if matches!(primary.as_str(), "sr" | "srp") {
            0x0c
        } else {
            0
        }
    });
    main | (dialect << 8)
}

fn mobi_main_language_code(language: &str) -> Option<u32> {
    // Main/dialect values follow calibre's IANA_MOBI table, cross-checked
    // against the MOBI header description and KindleUnpack's locale decoder.
    // Three-letter ISO 639 aliases retain the aliases already accepted by
    // this converter and cover common terminologic/bibliographic forms.
    Some(match language {
        "af" | "afr" => 54,
        "ar" | "ara" => 1,
        "as" | "asm" => 77,
        "az" | "aze" => 44,
        "be" | "bel" => 35,
        "bg" | "bul" => 2,
        "bn" | "ben" => 69,
        "ca" | "cat" => 3,
        "cs" | "ces" | "cze" => 5,
        "da" | "dan" => 6,
        "de" | "deu" | "ger" => 7,
        "el" | "ell" | "gre" => 8,
        "en" | "eng" => 9,
        "es" | "spa" => 10,
        "et" | "est" => 37,
        "eu" | "eus" | "baq" => 45,
        "fa" | "fas" | "per" => 41,
        "fi" | "fin" => 11,
        "fo" | "fao" => 56,
        "fr" | "fra" | "fre" => 12,
        "gu" | "guj" => 71,
        "he" | "heb" | "iw" => 13,
        "hi" | "hin" => 57,
        "hr" | "hrv" => 26,
        "hu" | "hun" => 14,
        "hy" | "hye" | "arm" => 43,
        "id" | "ind" => 33,
        "is" | "isl" | "ice" => 15,
        "it" | "ita" => 16,
        "ja" | "jpn" => 17,
        "ka" | "kat" | "geo" => 55,
        "kk" | "kaz" => 63,
        "kn" | "kan" => 75,
        "ko" | "kor" => 18,
        "kok" => 87,
        "lt" | "lit" => 39,
        "lv" | "lav" => 38,
        "mk" | "mkd" | "mac" => 47,
        "ml" | "mal" => 76,
        "mr" | "mar" => 78,
        "ms" | "msa" | "may" => 62,
        "mt" | "mlt" => 58,
        "ne" | "nep" => 97,
        "nl" | "nld" | "dut" => 19,
        "no" | "nor" => 20,
        "or" | "ori" => 72,
        "pa" | "pan" => 70,
        "pl" | "pol" => 21,
        "pt" | "por" => 22,
        "rm" | "roh" => 23,
        "ro" | "ron" | "rum" => 24,
        "ru" | "rus" => 25,
        "sa" | "san" => 79,
        "se" | "sme" => 59,
        "sk" | "slk" | "slo" => 27,
        "sl" | "slv" => 36,
        "sq" | "sqi" | "alb" => 28,
        "sr" | "srp" => 26,
        "st" | "sot" => 48,
        "sv" | "swe" => 29,
        "sw" | "swa" => 65,
        "ta" | "tam" => 73,
        "te" | "tel" => 74,
        "th" | "tha" => 30,
        "tn" | "tsn" => 50,
        "tr" | "tur" => 31,
        "ts" | "tso" => 49,
        "tt" | "tat" => 68,
        "uk" | "ukr" => 34,
        "ur" | "urd" => 32,
        "uz" | "uzb" => 67,
        "vi" | "vie" => 42,
        "wen" => 46,
        "xh" | "xho" => 52,
        "zh" | "chi" | "zho" => 4,
        "zu" | "zul" => 53,
        _ => return None,
    })
}

fn mobi_dialect_code(language: &str, region: &str) -> Option<u32> {
    Some(match (language, region) {
        ("ar" | "ara", "AE") => 56,
        ("ar" | "ara", "BH") => 60,
        ("ar" | "ara", "DZ") => 20,
        ("ar" | "ara", "EG") => 12,
        ("ar" | "ara", "IQ") => 8,
        ("ar" | "ara", "JO") => 44,
        ("ar" | "ara", "KW") => 52,
        ("ar" | "ara", "LB") => 48,
        ("ar" | "ara", "LY") => 16,
        ("ar" | "ara", "MA") => 24,
        ("ar" | "ara", "OM") => 32,
        ("ar" | "ara", "QA") => 64,
        ("ar" | "ara", "SA") => 4,
        ("ar" | "ara", "SY") => 40,
        ("ar" | "ara", "TN") => 28,
        ("ar" | "ara", "YE") => 36,
        ("de" | "deu" | "ger", "AT") => 12,
        ("de" | "deu" | "ger", "CH") => 8,
        ("de" | "deu" | "ger", "LI") => 20,
        ("de" | "deu" | "ger", "LU") => 16,
        ("en" | "eng", "AU") => 12,
        ("en" | "eng", "BZ") => 40,
        ("en" | "eng", "CA") => 16,
        ("en" | "eng", "GB") => 8,
        ("en" | "eng", "IE") => 24,
        ("en" | "eng", "JM") => 32,
        ("en" | "eng", "NZ") => 20,
        ("en" | "eng", "PH") => 52,
        ("en" | "eng", "TT") => 44,
        ("en" | "eng", "US") => 4,
        ("en" | "eng", "ZA") => 28,
        ("en" | "eng", "ZW") => 48,
        ("es" | "spa", "AR") => 44,
        ("es" | "spa", "BO") => 64,
        ("es" | "spa", "CL") => 52,
        ("es" | "spa", "CO") => 36,
        ("es" | "spa", "CR") => 20,
        ("es" | "spa", "DO") => 28,
        ("es" | "spa", "EC") => 48,
        ("es" | "spa", "ES") => 4,
        ("es" | "spa", "GT") => 16,
        ("es" | "spa", "HN") => 72,
        ("es" | "spa", "MX") => 8,
        ("es" | "spa", "NI") => 76,
        ("es" | "spa", "PA") => 24,
        ("es" | "spa", "PE") => 40,
        ("es" | "spa", "PR") => 80,
        ("es" | "spa", "PY") => 60,
        ("es" | "spa", "SV") => 68,
        ("es" | "spa", "UY") => 56,
        ("es" | "spa", "VE") => 32,
        ("fr" | "fra" | "fre", "BE") => 8,
        ("fr" | "fra" | "fre", "CA") => 12,
        ("fr" | "fra" | "fre", "CH") => 16,
        ("fr" | "fra" | "fre", "FR") => 4,
        ("fr" | "fra" | "fre", "LU") => 20,
        ("fr" | "fra" | "fre", "MC") => 24,
        ("it" | "ita", "CH") => 8,
        ("it" | "ita", "IT") => 4,
        ("nl" | "nld" | "dut", "BE") => 8,
        ("pt" | "por", "BR") => 4,
        ("pt" | "por", "PT") => 8,
        ("sr" | "srp", "RS") => 12,
        ("sv" | "swe", "FI") => 8,
        ("uz" | "uzb", "UZ") => 8,
        ("zh" | "chi" | "zho", "CN") => 8,
        ("zh" | "chi" | "zho", "HK") => 12,
        ("zh" | "chi" | "zho", "SG") => 16,
        ("zh" | "chi" | "zho", "TW") => 4,
        _ => return None,
    })
}

#[cfg(test)]
mod language_code_tests {
    use super::language_code;

    #[test]
    fn primary_language_codes_match_independent_mobi_references() {
        // Expected values are copied from calibre's independent IANA_MOBI
        // writer table, not generated from the implementation under test.
        for (tag, expected) in [
            ("af", 0x36),
            ("ar", 0x01),
            ("as", 0x4d),
            ("az", 0x2c),
            ("be", 0x23),
            ("bg", 0x02),
            ("bn", 0x45),
            ("ca", 0x03),
            ("cs", 0x05),
            ("da", 0x06),
            ("de", 0x07),
            ("el", 0x08),
            ("en", 0x09),
            ("es", 0x0a),
            ("et", 0x25),
            ("eu", 0x2d),
            ("fa", 0x29),
            ("fi", 0x0b),
            ("fo", 0x38),
            ("fr", 0x0c),
            ("gu", 0x47),
            ("he", 0x0d),
            ("hi", 0x39),
            ("hr", 0x1a),
            ("hu", 0x0e),
            ("hy", 0x2b),
            ("id", 0x21),
            ("is", 0x0f),
            ("it", 0x10),
            ("ja", 0x11),
            ("ka", 0x37),
            ("kk", 0x3f),
            ("kn", 0x4b),
            ("ko", 0x12),
            ("kok", 0x57),
            ("lt", 0x27),
            ("lv", 0x26),
            ("mk", 0x2f),
            ("ml", 0x4c),
            ("mr", 0x4e),
            ("ms", 0x3e),
            ("mt", 0x3a),
            ("ne", 0x61),
            ("nl", 0x13),
            ("no", 0x14),
            ("or", 0x48),
            ("pa", 0x46),
            ("pl", 0x15),
            ("pt", 0x16),
            ("rm", 0x17),
            ("ro", 0x18),
            ("ru", 0x19),
            ("sa", 0x4f),
            ("se", 0x3b),
            ("sk", 0x1b),
            ("sl", 0x24),
            ("sq", 0x1c),
            ("sr", 0x0c1a),
            ("st", 0x30),
            ("sv", 0x1d),
            ("sw", 0x41),
            ("ta", 0x49),
            ("te", 0x4a),
            ("th", 0x1e),
            ("tn", 0x32),
            ("tr", 0x1f),
            ("ts", 0x31),
            ("tt", 0x44),
            ("uk", 0x22),
            ("ur", 0x20),
            ("uz", 0x43),
            ("vi", 0x2a),
            ("wen", 0x2e),
            ("xh", 0x34),
            ("zh", 0x04),
            ("zu", 0x35),
        ] {
            assert_eq!(language_code(tag), expected, "primary code for {tag}");
        }
    }

    #[test]
    fn documented_regional_dialects_match_independent_mobi_references() {
        // These fixed byte expectations cover the regions in calibre's
        // IANA_MOBI table plus Arabic Iraq/Libya decoded by KindleUnpack.
        for (tag, expected) in [
            ("ar-AE", 0x3801),
            ("ar-BH", 0x3c01),
            ("ar-DZ", 0x1401),
            ("ar-EG", 0x0c01),
            ("ar-IQ", 0x0801),
            ("ar-JO", 0x2c01),
            ("ar-KW", 0x3401),
            ("ar-LB", 0x3001),
            ("ar-LY", 0x1001),
            ("ar-MA", 0x1801),
            ("ar-OM", 0x2001),
            ("ar-QA", 0x4001),
            ("ar-SA", 0x0401),
            ("ar-SY", 0x2801),
            ("ar-TN", 0x1c01),
            ("ar-YE", 0x2401),
            ("de-AT", 0x0c07),
            ("de-CH", 0x0807),
            ("de-LI", 0x1407),
            ("de-LU", 0x1007),
            ("en-AU", 0x0c09),
            ("en-BZ", 0x2809),
            ("en-CA", 0x1009),
            ("en-GB", 0x0809),
            ("en-IE", 0x1809),
            ("en-JM", 0x2009),
            ("en-NZ", 0x1409),
            ("en-PH", 0x3409),
            ("en-TT", 0x2c09),
            ("en-US", 0x0409),
            ("en-ZA", 0x1c09),
            ("en-ZW", 0x3009),
            ("es-AR", 0x2c0a),
            ("es-BO", 0x400a),
            ("es-CL", 0x340a),
            ("es-CO", 0x240a),
            ("es-CR", 0x140a),
            ("es-DO", 0x1c0a),
            ("es-EC", 0x300a),
            ("es-ES", 0x040a),
            ("es-GT", 0x100a),
            ("es-HN", 0x480a),
            ("es-MX", 0x080a),
            ("es-NI", 0x4c0a),
            ("es-PA", 0x180a),
            ("es-PE", 0x280a),
            ("es-PR", 0x500a),
            ("es-PY", 0x3c0a),
            ("es-SV", 0x440a),
            ("es-UY", 0x380a),
            ("es-VE", 0x200a),
            ("fr-BE", 0x080c),
            ("fr-CA", 0x0c0c),
            ("fr-CH", 0x100c),
            ("fr-FR", 0x040c),
            ("fr-LU", 0x140c),
            ("fr-MC", 0x180c),
            ("it-CH", 0x0810),
            ("it-IT", 0x0410),
            ("nl-BE", 0x0813),
            ("pt-BR", 0x0416),
            ("pt-PT", 0x0816),
            ("sr-RS", 0x0c1a),
            ("sv-FI", 0x081d),
            ("uz-UZ", 0x0843),
            ("zh-CN", 0x0804),
            ("zh-HK", 0x0c04),
            ("zh-SG", 0x1004),
            ("zh-TW", 0x0404),
        ] {
            assert_eq!(language_code(tag), expected, "regional dialect for {tag}");
        }
    }

    #[test]
    fn aliases_scripts_extensions_and_unknowns_keep_their_boundaries() {
        for (tag, expected) in [
            ("fas-IR", 0x0029),
            ("per-IR", 0x0029),
            ("eng-GB", 0x0809),
            ("EN-gb", 0x0809),
            ("deu-CH", 0x0807),
            ("ger-AT", 0x0c07),
            ("iw-IL", 0x000d),
            ("uz-UZ", 0x0843),
            ("uz-Cyrl-UZ", 0x0843),
            ("uz-Cyrl", 0x0043),
            ("zh-yue-Hant-HK", 0x0c04),
            ("en-Latn-GB-u-rg-USzzzz", 0x0809),
            ("en-u-rg-CAzzzz", 0x0009),
            ("en-x-GB", 0x0009),
            ("hr", 0x001a),
            ("hr-RS", 0x001a),
            ("sr", 0x0c1a),
            ("sr-Latn-RS", 0x0c1a),
            ("fa-IR", 0x0029),
            ("en-ZZ", 0x0009),
            ("zz-US", 0x0000),
            ("und", 0x0000),
        ] {
            assert_eq!(language_code(tag), expected, "boundary value for {tag}");
        }
    }
}
