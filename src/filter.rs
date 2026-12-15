//! Narrowing down a library that is already loaded: which of its films or
//! shows to list. Works on the items alone, so it is immediate and the
//! same offline.

use crate::api::Item;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Watched {
    No,
    /// Stopped part-way. The server only says this of films.
    Started,
    Yes,
}

/// What to list; `None` and `false` leave everything in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub genre: Option<String>,
    /// The first year of it, such as 1990.
    pub decade: Option<i32>,
    pub watched: Option<Watched>,
    /// The lowest community rating, out of ten.
    pub rating: Option<u8>,
    pub downloaded: bool,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether to list `item`; `downloaded` says if it, or any of a show's
    /// episodes, is saved on this computer.
    pub fn matches(&self, item: &Item, downloaded: bool) -> bool {
        let started = item.resume_secs() > 0.0 || item.progress().is_some();
        self.genre
            .as_ref()
            .is_none_or(|genre| item.genres.contains(genre))
            && self
                .decade
                .is_none_or(|start| item.production_year.map(decade) == Some(start))
            && self.watched.is_none_or(|watched| match watched {
                Watched::Yes => item.played(),
                Watched::No => !item.played(),
                Watched::Started => !item.played() && started,
            })
            && self
                .rating
                .is_none_or(|least| item.community_rating.is_some_and(|r| r >= f64::from(least)))
            && (downloaded || !self.downloaded)
    }
}

fn decade(year: i32) -> i32 {
    year.div_euclid(10) * 10
}

/// The genres found among `items`, by name.
pub fn genres(items: &[Item]) -> BTreeSet<String> {
    items.iter().flat_map(|item| item.genres.clone()).collect()
}

/// The decades `items` are from, oldest first.
pub fn decades(items: &[Item]) -> BTreeSet<i32> {
    items
        .iter()
        .filter_map(|item| item.production_year)
        .map(decade)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(year: i32, genres: &[&str], rating: f64) -> Item {
        Item {
            production_year: Some(year),
            genres: genres.iter().map(|genre| genre.to_string()).collect(),
            community_rating: Some(rating),
            ..Item::default()
        }
    }

    #[test]
    fn filters_combine() {
        let film = film(1999, &["Action", "Drama"], 7.5);
        assert!(Filter::default().matches(&film, false));
        let mut filter = Filter {
            genre: Some("Drama".into()),
            decade: Some(1990),
            rating: Some(7),
            ..Filter::default()
        };
        assert!(filter.matches(&film, false));
        filter.rating = Some(8);
        assert!(!filter.matches(&film, false));
        filter.rating = None;
        filter.downloaded = true;
        assert!(!filter.matches(&film, false));
        assert!(filter.matches(&film, true));
        filter.decade = Some(2000);
        assert!(!filter.matches(&film, true));
        // Nothing is known about it, so it cannot be what was asked for.
        assert!(!filter.matches(&Item::default(), true));
    }

    #[test]
    fn watched_states() {
        let only = |watched| Filter {
            watched: Some(watched),
            ..Filter::default()
        };
        let mut item = film(1999, &[], 5.0);
        assert!(only(Watched::No).matches(&item, false));
        assert!(!only(Watched::Started).matches(&item, false));
        item.set_progress(600.0, 6000.0);
        assert!(only(Watched::No).matches(&item, false));
        assert!(only(Watched::Started).matches(&item, false));
        item.set_played(true);
        assert!(only(Watched::Yes).matches(&item, false));
        assert!(!only(Watched::No).matches(&item, false));
    }

    #[test]
    fn choices_come_from_the_items() {
        let items = [
            film(2003, &["Drama"], 5.0),
            film(1999, &["Action", "Drama"], 5.0),
            film(1990, &[], 5.0),
        ];
        assert!(genres(&items).iter().eq(["Action", "Drama"]));
        assert!(decades(&items).into_iter().eq([1990, 2000]));
    }
}
