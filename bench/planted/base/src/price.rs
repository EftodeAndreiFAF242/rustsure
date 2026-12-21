#[derive(Debug, PartialEq)]
pub enum PriceError {
    NotANumber,
    TooLarge,
}

/// Total in cents.
pub fn total(price: u32, count: u32) -> Result<u32, PriceError> {
    price.checked_mul(count).ok_or(PriceError::TooLarge)
}

/// Reads `12` or `12.50` as cents.
pub fn parse(text: &str) -> Result<u32, PriceError> {
    let (whole, cents) = text.split_once('.').unwrap_or((text, "00"));
    if cents.len() != 2 {
        return Err(PriceError::NotANumber);
    }
    let whole: u32 = whole.parse().map_err(|_| PriceError::NotANumber)?;
    let cents: u32 = cents.parse().map_err(|_| PriceError::NotANumber)?;
    whole
        .checked_mul(100)
        .and_then(|w| w.checked_add(cents))
        .ok_or(PriceError::TooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals() {
        assert_eq!(total(250, 4), Ok(1000));
        assert_eq!(total(u32::MAX, 2), Err(PriceError::TooLarge));
    }

    #[test]
    fn parses() {
        assert_eq!(parse("12.50"), Ok(1250));
        assert_eq!(parse("12"), Ok(1200));
        assert_eq!(parse("x"), Err(PriceError::NotANumber));
    }
}
