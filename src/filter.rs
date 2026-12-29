//! Narrowing down a library that is already loaded: which of its films or
//! shows to list. Works on the items alone, so it is immediate and the
//! same offline. For listings too long to load whole the server is told
//! what to leave out.

use crate::api::{Item, Query};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Watched {
    No,
    /// Stopped part-way. The server only says this of films.
    Started,
    Yes,
}

/// What to list; `None`, `false` and nothing chosen leave everything in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// An item has to have all of these.
    pub genres: Vec<String>,
    /// The first year of each, such as 1990. Any of them will do.
    pub decades: Vec<i32>,
    pub watched: Option<Watched>,
    /// The lowest community rating, out of ten.
    pub rating: Option<u8>,
    pub downloaded: bool,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Has the server leave out what this does. It cannot know what is
    /// downloaded.
    pub fn ask(&self, mut query: Query) -> Query {
        if !self.genres.is_empty() {
            // The server takes several as one of which is enough. Which of
            // its finds have them all, `has_genres` says.
            query = query.with("Genres", self.genres.join("|"));
        }
        if !self.decades.is_empty() {
            let years = self.decades.iter().flat_map(|start| *start..*start + 10);
            let years: Vec<String> = years.map(|year| year.to_string()).collect();
            query = query.with("Years", years.join(","));
        }
        if let Some(rating) = self.rating {
            query = query.with("MinCommunityRating", rating.to_string());
        }
        if let Some(watched) = self.watched {
            let state = match watched {
                Watched::No => "IsUnplayed",
                Watched::Started => "IsResumable",
                Watched::Yes => "IsPlayed",
            };
            query = query.with("Filters", state);
        }
        query
    }

    /// Whether `item` has every genre that was chosen.
    pub fn has_genres(&self, item: &Item) -> bool {
        self.genres.iter().all(|genre| item.genres.contains(genre))
    }

    /// Whether to list `item`; `downloaded` says if it, or any of a show's
    /// episodes, is saved on this computer.
    pub fn matches(&self, item: &Item, downloaded: bool) -> bool {
        let started = item.resume_secs() > 0.0 || item.progress().is_some();
        let genre = self.has_genres(item);
        let from = item.production_year.map(decade);
        let decade =
            self.decades.is_empty() || from.is_some_and(|from| self.decades.contains(&from));
        genre
            && decade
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

pub fn decade(year: i32) -> i32 {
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
            genres: vec!["Drama".into()],
            decades: vec![1990],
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
        filter.decades = vec![2000];
        assert!(!filter.matches(&film, true));
        // Nothing is known about it, so it cannot be what was asked for.
        assert!(!filter.matches(&Item::default(), true));
    }

    #[test]
    fn asking_the_server() {
        let filter = Filter {
            genres: vec!["Drama".into()],
            decades: vec![1990],
            watched: Some(Watched::No),
            rating: Some(7),
            downloaded: false,
        };
        let key = filter.ask(Query::default()).key();
        for part in [
            "Genres=Drama",
            "Years=1990,1991,",
            ",1999&",
            "Filters=IsUnplayed",
            "MinCommunityRating=7",
        ] {
            assert!(key.contains(part), "{part} missing from {key}");
        }
        let nothing = Filter::default().ask(Query::default());
        assert_eq!(nothing, Query::default());
    }

    #[test]
    fn all_the_genres_and_any_of_the_decades() {
        let filter = Filter {
            genres: vec!["Drama".into(), "Comedy".into()],
            decades: vec![1980, 2000],
            ..Filter::default()
        };
        assert!(filter.matches(&film(1985, &["Comedy", "Drama"], 5.0), false));
        assert!(filter.matches(&film(2003, &["Drama", "Action", "Comedy"], 5.0), false));
        // One of the two genres is not enough, nor another decade.
        assert!(!filter.matches(&film(1985, &["Comedy"], 5.0), false));
        assert!(!filter.matches(&film(1995, &["Comedy", "Drama"], 5.0), false));
        let key = filter.ask(Query::default()).key();
        assert!(key.contains("Genres=Drama|Comedy"), "{key}");
        assert!(key.contains("1989,2000"), "{key}");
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
