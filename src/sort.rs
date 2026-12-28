//! The order a library is listed in. Like the filters this works on the
//! loaded items, so it is immediate and the same offline. For listings too
//! long to load whole it is the server that sorts.

use crate::api::{Item, Query};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SortBy {
    /// The order the server lists a library in, which knows to skip "The"
    /// and the like.
    #[default]
    Name,
    Added,
    Released,
    Rating,
    Length,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sort {
    pub by: SortBy,
    /// The other way round than one would first want it; see `ascending`.
    pub reversed: bool,
}

impl Sort {
    /// The order after `by` was picked: picking the current one again
    /// turns it round.
    pub fn pick(self, by: SortBy) -> Self {
        Self {
            by,
            reversed: self.by == by && !self.reversed,
        }
    }

    /// From low to high. Names start at A and lengths with the shortest;
    /// everything else starts with the newest or best.
    pub fn ascending(self) -> bool {
        matches!(self.by, SortBy::Name | SortBy::Length) != self.reversed
    }

    /// Has the server sort what `query` finds, the way `apply` would.
    pub fn ask(self, query: Query) -> Query {
        let by = match self.by {
            SortBy::Name => "SortName",
            SortBy::Added => "DateCreated,SortName",
            SortBy::Released => "PremiereDate,ProductionYear,SortName",
            SortBy::Rating => "CommunityRating,SortName",
            SortBy::Length => "Runtime,SortName",
        };
        let order = if self.ascending() {
            "Ascending"
        } else {
            "Descending"
        };
        query.with("SortBy", by).with("SortOrder", order)
    }

    /// Orders `places`, which point into `items` and start out by name.
    /// Equal items stay by name; those lacking what is sorted by go last,
    /// whichever way round.
    pub fn apply(self, items: &[Item], places: &mut [usize]) {
        let turned = |order: Ordering| {
            if self.ascending() {
                order
            } else {
                order.reverse()
            }
        };
        match self.by {
            SortBy::Name => {
                if !self.ascending() {
                    places.reverse();
                }
            }
            SortBy::Added => places.sort_by(|a, b| {
                let date = |place: &usize| items[*place].date_created.as_deref();
                missing_last(date(a), date(b), |a, b| turned(a.cmp(b)))
            }),
            SortBy::Released => places.sort_by(|a, b| {
                missing_last(released(&items[*a]), released(&items[*b]), |a, b| {
                    turned(a.cmp(b))
                })
            }),
            SortBy::Rating => places.sort_by(|a, b| {
                let rating = |place: &usize| items[*place].community_rating;
                missing_last(rating(a), rating(b), |a, b| turned(a.total_cmp(b)))
            }),
            SortBy::Length => places.sort_by(|a, b| {
                let length = |place: &usize| items[*place].run_time_ticks;
                missing_last(length(a), length(b), |a, b| turned(a.cmp(b)))
            }),
        }
    }
}

/// The year, and the full date if it is known. Dates come as
/// "1999-03-31T00:00:00Z", which sorts as text.
fn released(item: &Item) -> Option<(i32, Option<&str>)> {
    let date = item.premiere_date.as_deref();
    let year = item
        .production_year
        .or_else(|| date?.get(..4)?.parse().ok())?;
    Some((year, date))
}

fn missing_last<T>(
    a: Option<T>,
    b: Option<T>,
    compare: impl FnOnce(&T, &T) -> Ordering,
) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => compare(&a, &b),
        (a, b) => b.is_some().cmp(&a.is_some()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(items: &[Item], by: SortBy, reversed: bool) -> Vec<usize> {
        let mut places: Vec<usize> = (0..items.len()).collect();
        Sort { by, reversed }.apply(items, &mut places);
        places
    }

    #[test]
    fn missing_values_go_last_both_ways() {
        let rated = |community_rating| Item {
            community_rating,
            ..Item::default()
        };
        let items = [rated(None), rated(Some(6.0)), rated(Some(8.0)), rated(None)];
        assert_eq!(order(&items, SortBy::Rating, false), [2, 1, 0, 3]);
        assert_eq!(order(&items, SortBy::Rating, true), [1, 2, 0, 3]);
    }

    #[test]
    fn equal_items_stay_by_name() {
        let lasting = |ticks| Item {
            run_time_ticks: Some(ticks),
            ..Item::default()
        };
        let items = [lasting(5), lasting(9), lasting(5), lasting(9)];
        assert_eq!(order(&items, SortBy::Length, false), [0, 2, 1, 3]);
        assert_eq!(order(&items, SortBy::Length, true), [1, 3, 0, 2]);
        assert_eq!(order(&items, SortBy::Name, true), [3, 2, 1, 0]);
    }

    #[test]
    fn dates_order_within_a_year() {
        let out = |year, date: Option<&str>| Item {
            production_year: year,
            premiere_date: date.map(String::from),
            ..Item::default()
        };
        let items = [
            out(Some(1999), Some("1999-03-31T00:00:00Z")),
            out(Some(2001), None),
            out(Some(1999), Some("1999-10-15T00:00:00Z")),
            out(None, None),
            out(None, Some("2020-01-01T00:00:00Z")),
        ];
        assert_eq!(order(&items, SortBy::Released, false), [4, 1, 2, 0, 3]);
    }

    #[test]
    fn picking_again_turns_round() {
        let sort = Sort::default().pick(SortBy::Rating);
        assert!(!sort.ascending());
        let sort = sort.pick(SortBy::Rating);
        assert!(sort.ascending());
        assert!(sort.pick(SortBy::Name).ascending());
    }
}
