//! Sorting a title's people into the credits a details page names: who directed it, who wrote it,
//! who shot it, and who is in it.
//!
//! Jellyfin's people carry a type (Actor, Director, Writer, Producer…) and a free-text role. For
//! crew the role is the job as the metadata source spelled it, and the type is not always the job:
//! the TMDb importer files a "Casting Director" or a "Screenplay" credit under Director in some
//! libraries. So the role decides first and the type second.

use crate::backend::models::CastMember;

/// The credits of one title, each list in the order the server gave, one entry per person.
#[derive(Debug, Clone, Default)]
pub struct Credits {
    pub directors: Vec<CastMember>,
    pub writers: Vec<CastMember>,
    pub cinematographers: Vec<CastMember>,
    /// Actors and guest stars. One card per person; someone who plays two parts has both roles
    /// joined with " / ".
    pub cast: Vec<CastMember>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Director,
    Writer,
    Cinematographer,
    Cast,
}

fn norm(s: Option<&str>) -> String {
    s.unwrap_or_default().trim().to_ascii_lowercase()
}

fn is_writer_role(role: &str) -> bool {
    ["writer", "screenplay", "novel", "story", "teleplay", "author", "written by"]
        .iter()
        .any(|w| role.contains(w))
}

fn is_cinematographer_role(role: &str) -> bool {
    role.contains("director of photography") || role.contains("cinematograph")
}

/// The one credit `person` belongs under, or `None` for people the page doesn't name (producers,
/// composers, casting directors…).
fn kind_of(person: &CastMember) -> Option<Kind> {
    let role = norm(person.role.as_deref());
    let ty = norm(person.member_type.as_deref());

    if is_cinematographer_role(&role) || ty == "cinematographer" {
        return Some(Kind::Cinematographer);
    }
    match ty.as_str() {
        "actor" | "gueststar" => return Some(Kind::Cast),
        "writer" | "author" => return Some(Kind::Writer),
        _ => {}
    }
    if is_writer_role(&role) {
        return Some(Kind::Writer);
    }
    match ty.as_str() {
        // A Director credit names a director only when its job says so (or says nothing).
        "director" => matches!(role.as_str(), "" | "director" | "co-director" | "directed by")
            .then_some(Kind::Director),
        // Old servers leave the type out; their people are the cast.
        "" => Some(Kind::Cast),
        _ => None,
    }
}

/// The key that makes two entries the same person: the server id, or the name when a server
/// lists someone without one.
fn person_key(person: &CastMember) -> String {
    if person.id.trim().is_empty() {
        format!("name:{}", person.name.trim().to_lowercase())
    } else {
        person.id.clone()
    }
}

fn push_unique(list: &mut Vec<CastMember>, person: &CastMember, join_roles: bool) {
    let key = person_key(person);
    if let Some(existing) = list.iter_mut().find(|p| person_key(p) == key) {
        if join_roles {
            let extra = person.role.as_deref().map(str::trim).unwrap_or_default();
            if !extra.is_empty() {
                let current = existing.role.get_or_insert_with(String::new);
                let already = current.split(" / ").any(|r| r.eq_ignore_ascii_case(extra));
                if !already {
                    if !current.is_empty() {
                        current.push_str(" / ");
                    }
                    current.push_str(extra);
                }
            }
        }
        return;
    }
    list.push(person.clone());
}

/// Sorts `people` into the credits a details page shows.
pub fn credits(people: &[CastMember]) -> Credits {
    let mut out = Credits::default();
    for person in people.iter().filter(|p| !p.name.trim().is_empty()) {
        match kind_of(person) {
            Some(Kind::Director) => push_unique(&mut out.directors, person, false),
            Some(Kind::Writer) => push_unique(&mut out.writers, person, false),
            Some(Kind::Cinematographer) => push_unique(&mut out.cinematographers, person, false),
            Some(Kind::Cast) => push_unique(&mut out.cast, person, true),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, name: &str, ty: Option<&str>, role: Option<&str>) -> CastMember {
        CastMember {
            id: id.into(),
            name: name.into(),
            role: role.map(Into::into),
            member_type: ty.map(Into::into),
            primary_image_tag: None,
            image_url: None,
            fallback_image_url: None,
        }
    }

    fn names(list: &[CastMember]) -> Vec<&str> {
        list.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn crew_is_sorted_by_job_and_the_rest_left_out() {
        let people = vec![
            p("1", "Ana Actor", Some("Actor"), Some("Lead")),
            p("2", "Dee Director", Some("Director"), None),
            p("3", "Wes Writer", Some("Writer"), Some("Screenplay")),
            p("4", "Paul Producer", Some("Producer"), Some("Executive Producer")),
            p("5", "Cass Casting", Some("Director"), Some("Casting Director")),
            p("6", "Sam Script", Some("Director"), Some("Screenplay")),
            p("7", "Phil Photo", None, Some("Director of Photography")),
            p("8", "Gus Guest", Some("GuestStar"), Some("Bartender")),
            p("9", "Cora Composer", Some("Composer"), None),
            p("10", "Rex Director", Some("Director"), Some("Director")),
        ];
        let c = credits(&people);
        assert_eq!(names(&c.directors), ["Dee Director", "Rex Director"]);
        assert_eq!(names(&c.writers), ["Wes Writer", "Sam Script"]);
        assert_eq!(names(&c.cinematographers), ["Phil Photo"]);
        assert_eq!(names(&c.cast), ["Ana Actor", "Gus Guest"]);
    }

    #[test]
    fn one_person_per_credit_and_two_parts_share_a_card() {
        let people = vec![
            p("1", "Nora Novel", Some("Writer"), Some("Novel")),
            p("1", "Nora Novel", Some("Writer"), Some("Screenplay")),
            p("2", "Dual Role", Some("Actor"), Some("Twin A")),
            p("2", "Dual Role", Some("Actor"), Some("Twin B")),
            p("2", "Dual Role", Some("Actor"), Some("twin a")),
            p("3", "Auteur", Some("Director"), None),
            p("3", "Auteur", Some("Writer"), Some("Writer")),
        ];
        let c = credits(&people);
        assert_eq!(names(&c.writers), ["Nora Novel", "Auteur"]);
        assert_eq!(c.cast.len(), 1);
        assert_eq!(c.cast[0].role.as_deref(), Some("Twin A / Twin B"));
        assert_eq!(names(&c.directors), ["Auteur"]);
    }

    #[test]
    fn untyped_people_are_cast_and_nameless_ones_are_dropped() {
        let people = vec![
            p("", "No Id", None, Some("Herself")),
            p("", "no id", None, Some("Narrator")),
            p("9", "  ", Some("Actor"), None),
        ];
        let c = credits(&people);
        assert_eq!(names(&c.cast), ["No Id"]);
        assert_eq!(c.cast[0].role.as_deref(), Some("Herself / Narrator"));
    }
}
