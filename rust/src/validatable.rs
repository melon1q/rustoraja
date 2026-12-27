pub trait Validatable {
    /// Returns whether the value is usable. Implementations may repair missing or out-of-range
    /// fields first, which is why this takes `&mut self`.
    fn validate(&mut self) -> bool;
}

/// Drops missing (`None`) and invalid elements, keeping the order of the rest.
pub fn remove_invalid_elements<T: Validatable>(
    elements: impl IntoIterator<Item = Option<T>>,
) -> Vec<T> {
    elements
        .into_iter()
        .flatten()
        .filter_map(|mut element| element.validate().then_some(element))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct Entry(i32);

    impl Validatable for Entry {
        fn validate(&mut self) -> bool {
            self.0 = self.0.min(10);
            self.0 >= 0
        }
    }

    #[test]
    fn drops_missing_and_invalid_and_keeps_repairs() {
        let result = remove_invalid_elements([
            Some(Entry(3)),
            None,
            Some(Entry(-1)),
            Some(Entry(99)),
            Some(Entry(0)),
        ]);
        assert_eq!(result, [Entry(3), Entry(10), Entry(0)]);
        assert!(remove_invalid_elements::<Entry>([None, None]).is_empty());
    }
}
