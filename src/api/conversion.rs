use super::warnings::WarningCollector;
use crate::{Compression, Error, Result, epub, kf8, kindle};

/// Parse the EPUB without retaining a borrow of its compressed input.
pub(super) fn parse_book(input: &[u8]) -> Result<(crate::book::Book, WarningCollector)> {
    let mut warnings = WarningCollector::new();
    let book = epub::parse_epub_with_warnings(input, &mut warnings)?;
    Ok((book, warnings))
}

/// Parse, normalize, and build the common KF8 representation for the memory API.
pub(super) fn build_kf8(
    input: &[u8],
    compression: Compression,
) -> Result<(kf8::Kf8Book, WarningCollector)> {
    let (book, warnings) = parse_book(input)?;
    build_parsed_kf8(book, compression, warnings)
}

pub(super) fn build_parsed_kf8(
    book: crate::book::Book,
    compression: Compression,
    mut warnings: WarningCollector,
) -> Result<(kf8::Kf8Book, WarningCollector)> {
    let kindle_book = kindle::normalize(book);
    let compression = match compression {
        Compression::None => kf8::TextCompression::None,
        Compression::PalmDoc => kf8::TextCompression::PalmDoc,
    };
    let kf8_book = kf8::build(kindle_book, compression, &mut warnings)
        .map_err(|error| Error::Kf8Build(error.to_string()))?;
    Ok((kf8_book, warnings))
}
