//! The people who took part in a film or a show: the row of them on its page,
//! and the page of each.

use super::detail::in_full;
use super::widgets::{ROW_GAP, card, card_with, row_title};
use super::{AppView, CARD_GAP, CARD_W, Content, Kind, Sections};
use crate::api::{Client, Details, Item, Person, Query, Unreachable};
use crate::library::Loaded;
use crate::text::{date, tr, tr_with};
use crate::theme::theme;
use anyhow::Result;
use gpui::{AnyElement, Context, Div, div, prelude::*, px, rgb};

/// The rows of a person's page: what each lists, and as what type.
const ROWS: [(&str, &str); 3] = [
    ("Movies", "Movie"),
    ("Shows", "Series"),
    ("Episodes", "Episode"),
];
/// How many items such a row holds. Its title opens a page of them all.
const ROW_ITEMS: usize = 50;
/// The number of the row of people on an item's page.
const CAST_ROW: usize = 0;

/// Everything of a type that a person took part in, newest first.
fn works(person_id: &str, types: &str) -> Query {
    Query::of_types(types)
        .with("PersonIds", person_id)
        .with("SortBy", "PremiereDate,ProductionYear,SortName")
        .with("SortOrder", "Descending")
}

/// The rows of a person's page that have anything in them.
fn rows(client: &Client, person_id: &str) -> Result<Loaded<Sections>> {
    let mut rows = Vec::new();
    for (title, types) in ROWS {
        match client.list(&works(person_id, types), 0, ROW_ITEMS) {
            Ok((items, _)) if items.is_empty() => {}
            Ok((items, _)) => rows.push((title.to_string(), items)),
            Err(error) if error.is::<Unreachable>() => {
                return Ok(Loaded {
                    data: rows,
                    offline: true,
                });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(Loaded {
        data: rows,
        offline: false,
    })
}

impl AppView {
    pub(super) fn open_person(&mut self, person: &Item, cx: &mut Context<Self>) {
        let id = self.page(cx, Kind::Person, &person.name, Some(person.clone()));
        let person_id = person.id.clone();
        self.load(
            id,
            format!("person:{person_id}"),
            cx,
            || None,
            move |client| {
                let (item, details) = in_full(&client, &person_id);
                let Loaded {
                    data: sections,
                    offline,
                } = rows(&client, &person_id)?;
                let content = Content {
                    details,
                    sections,
                    ..Content::default()
                };
                Ok(Loaded {
                    data: (item, content),
                    offline,
                })
            },
        );
    }

    pub(super) fn render_person(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(page), Some(client)) = (self.pages.last(), self.client.clone()) else {
            return div().into_any_element();
        };
        let Some(person) = page.item.clone() else {
            return div().into_any_element();
        };
        let (details, sections) = (page.content.details.clone(), page.content.sections.clone());
        let mut column = div()
            .id("person")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .pb(px(ROW_GAP))
            .child(self.render_header(&person, &details, &client, cx));
        for (index, (title, types)) in ROWS.into_iter().enumerate() {
            let Some((_, items)) = sections.iter().find(|(name, _)| name == title) else {
                continue;
            };
            let cards = items.iter().map(|item| card(item, &client, false, cx));
            let cards = cards.collect();
            let whole = works(&person.id, types);
            let name = person.name.clone();
            let title = row_title(format!("{} ›", tr(title)))
                .id(title)
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(theme().accent)))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.open_query(&name, whole.clone(), cx)),
                );
            // The title is as wide as its text, not as the page.
            let title = div().flex().child(title);
            column = column.child(self.card_row(index, title, cards));
        }
        column.into_any_element()
    }

    /// The row of an item's cast and crew, if it has any.
    pub(super) fn render_cast(&mut self, people: &[Person], cx: &mut Context<Self>) -> Option<Div> {
        let client = self.client.clone()?;
        let people = credited(people, |_| true);
        if people.is_empty() {
            return None;
        }
        // Some films credit hundreds. Pictures are fetched only for those
        // in view and as many again.
        let passed = f32::from(-self.row_scroll(CAST_ROW).offset().x) / (CARD_W + CARD_GAP);
        let near = passed.max(0.) as usize + 2 * self.cols;
        let cards = people
            .into_iter()
            .enumerate()
            .map(|(index, (person, part))| {
                let mut item = person.item();
                if index > near {
                    item.image_tags.clear();
                }
                card_with(&item, part, &client, false, cx)
            });
        let cards = cards.collect();
        let row = self.card_row(CAST_ROW, row_title(tr("Cast and crew")), cards);
        Some(row.pt_3().pb(px(ROW_GAP)))
    }
}

/// Those among an item's people that `wanted` picks, with what they did.
/// Someone who wrote the script and also plays in it is listed twice there,
/// and here once.
pub(super) fn credited(
    people: &[Person],
    wanted: impl Fn(&Person) -> bool,
) -> Vec<(&Person, String)> {
    let mut found: Vec<(&Person, Vec<String>)> = Vec::new();
    for person in people.iter().filter(|person| wanted(person)) {
        let part = part(person);
        match found.iter_mut().find(|(known, _)| known.id == person.id) {
            Some((_, parts)) if parts.contains(&part) => {}
            Some((_, parts)) => parts.push(part),
            None => found.push((person, vec![part])),
        }
    }
    let found = found.into_iter();
    found
        .map(|(person, parts)| (person, parts.join(", ")))
        .collect()
}

/// Whom someone plays or, for the crew, what they do.
fn part(person: &Person) -> String {
    let role = person.role.clone().filter(|role| !role.is_empty());
    role.unwrap_or_else(|| {
        let kind = match person.kind.as_str() {
            "Actor" => "Actor",
            "GuestStar" => "Guest star",
            "Director" => "Director",
            "Writer" => "Writer",
            "Producer" => "Producer",
            "Composer" => "Composer",
            "Creator" => "Creator",
            "Editor" => "Editor",
            // What the server calls it is better than nothing.
            other => return other.to_string(),
        };
        tr(kind).to_string()
    })
}

/// When and where someone was born, and when they died.
pub(super) fn life(person: &Item, details: &Details) -> Vec<String> {
    let mut facts = Vec::new();
    if let Some(born) = person.premiere_date.as_deref().and_then(date) {
        facts.push(tr_with("Born {0}", &[&born]));
    }
    facts.extend(details.production_locations.first().cloned());
    if let Some(died) = person.end_date.as_deref().and_then(date) {
        facts.push(tr_with("Died {0}", &[&died]));
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_are_credited_once() {
        let person = |id: &str, kind: &str, role: Option<&str>| Person {
            id: id.into(),
            kind: kind.into(),
            role: role.map(String::from),
            ..Person::default()
        };
        let people = [
            person("a", "Actor", Some("Keeper")),
            person("b", "Writer", None),
            person("a", "Writer", Some("")),
            person("b", "Writer", None),
        ];
        let all = credited(&people, |_| true);
        let all: Vec<_> = all
            .iter()
            .map(|(p, part)| (p.id.as_str(), part.as_str()))
            .collect();
        assert_eq!(all, [("a", "Keeper, Writer"), ("b", "Writer")]);
        let writers = credited(&people, |person| person.kind == "Writer");
        let writers: Vec<_> = writers.iter().map(|(p, _)| p.id.as_str()).collect();
        assert_eq!(writers, ["b", "a"]);
    }
}
