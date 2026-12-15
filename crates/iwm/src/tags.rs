//! Sets of the tags 1 to 9, as in dwm.

use std::fmt;

/// A window carries one or more tags. The view shows every window that shares a tag with it.
///
/// ```
/// use iwm::Tags;
/// let view = Tags::single(2).unwrap();
/// assert!(!view.intersects(Tags::single(3).unwrap()));
/// assert!(Tags::ALL.intersects(view));
/// assert_eq!(view.toggled(view), None);
/// assert_eq!(view.toggled(Tags::single(9).unwrap()).unwrap().to_string(), "2,9");
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Tags(u16);

impl Tags {
    /// The highest tag number.
    pub const COUNT: u8 = 9;
    pub const ALL: Self = Self((1 << Self::COUNT) - 1);
    pub const FIRST: Self = Self(1);

    /// The set that holds only tag `number`, from 1 to [`Self::COUNT`].
    pub const fn single(number: u8) -> Option<Self> {
        if number >= 1 && number <= Self::COUNT {
            Some(Self(1 << (number - 1)))
        } else {
            None
        }
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// Add the tags of `other` that are absent and remove the ones that are present.
    /// Return `None` instead of an empty set.
    pub const fn toggled(self, other: Self) -> Option<Self> {
        let bits = self.0 ^ other.0;
        if bits == 0 { None } else { Some(Self(bits)) }
    }
}

impl fmt::Display for Tags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut separator = "";
        for number in 1..=Self::COUNT {
            if self.0 & (1 << (number - 1)) != 0 {
                write!(f, "{separator}{number}")?;
                separator = ",";
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_numbers_one_to_nine_name_a_tag() {
        assert_eq!(Tags::single(0), None);
        assert_eq!(Tags::single(10), None);
        assert_eq!(Tags::single(1), Some(Tags::FIRST));
        assert_eq!(Tags::ALL.to_string(), "1,2,3,4,5,6,7,8,9");
    }
}
