//! Projects' logos as the terminal draws them: made when a logo arrives
//! or changes, at the sizes the screens show them, so drawing a frame
//! only shows them. Making one encodes it for the terminal, which is too
//! slow to do every frame.

use std::collections::BTreeMap;

use gc_domain::World;
use gc_domain::id::ProjectId;
use gc_domain::project::Logo;
use gc_ui::picture::{Graphics, Picture};
use ratatui::layout::Size;

/// The most a logo takes in a project's header: its row, two columns,
/// which a square logo fills.
pub(crate) const ICON: Size = Size::new(2, 1);

/// The most a logo takes on a project's overview, beside its README:
/// eight rows, and as wide as a wide logo needs at half that.
pub(crate) const BANNER: Size = Size::new(32, 8);

/// Each project's logo, made for the terminal at both sizes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pictures {
    graphics: Graphics,
    made: BTreeMap<ProjectId, Made>,
}

/// One project's logo, and its pictures.
#[derive(Debug, Clone)]
struct Made {
    /// The logo they were made from, to tell when it changes.
    logo: Logo,
    icon: Option<Picture>,
    banner: Option<Picture>,
}

impl Pictures {
    /// None yet, made with `graphics`.
    pub(crate) fn new(graphics: Graphics) -> Self {
        Self {
            graphics,
            made: BTreeMap::new(),
        }
    }

    /// Makes the pictures of the logos in `world` that are new or
    /// changed, and forgets those of projects without one.
    pub(crate) fn sync(&mut self, world: &World) {
        let logos: BTreeMap<&ProjectId, &Logo> = world
            .projects()
            .filter_map(|p| p.logo.as_ref().map(|logo| (&p.id, logo)))
            .collect();
        self.made.retain(|id, _| logos.contains_key(id));
        for (id, logo) in logos {
            if self.made.get(id).is_none_or(|made| made.logo != *logo) {
                let made = Self::made(&self.graphics, logo.clone());
                self.made.insert(id.clone(), made);
            }
        }
    }

    /// Makes every picture again, if the terminal may have lost them: it
    /// had them sent once, and wasn't showing then (a tmux pane out of
    /// sight, say). Only kitty's graphics need it.
    pub(crate) fn remake(&mut self) {
        if !self.graphics.sends_once() {
            return;
        }
        for made in self.made.values_mut() {
            *made = Self::made(&self.graphics, made.logo.clone());
        }
    }

    /// `project`'s logo for its header, if it has one.
    pub(crate) fn icon(&self, project: &ProjectId) -> Option<&Picture> {
        self.made.get(project)?.icon.as_ref()
    }

    /// `project`'s logo for its overview, if it has one.
    pub(crate) fn banner(&self, project: &ProjectId) -> Option<&Picture> {
        self.made.get(project)?.banner.as_ref()
    }

    /// `logo` made with `graphics` at both sizes.
    fn made(graphics: &Graphics, logo: Logo) -> Made {
        Made {
            icon: graphics.picture(&logo, ICON),
            banner: graphics.picture(&logo, BANNER),
            logo,
        }
    }
}

#[cfg(test)]
mod tests {
    use gc_domain::DomainEvent;
    use gc_domain::project::Project;

    use super::*;

    fn world(logo: Option<Logo>) -> World {
        let project = Project {
            logo,
            ..Project::new(ProjectId::new("airshell"))
        };
        [DomainEvent::ProjectUpserted {
            project,
            at: "2026-10-18T12:00:00Z".parse().expect("a time"),
        }]
        .into_iter()
        .collect()
    }

    fn square(shade: u8) -> Logo {
        Logo::new(1, 1, vec![shade, shade, shade, 255]).expect("a pixel")
    }

    #[test]
    fn pictures_are_made_once_per_logo_and_go_with_it() {
        let id = ProjectId::new("airshell");
        let mut pictures = Pictures::default();
        pictures.sync(&world(Some(square(1))));
        let icon = pictures.icon(&id).cloned().expect("an icon");
        assert_eq!(icon.size(), ICON);
        assert_eq!(
            pictures.banner(&id).map(Picture::size),
            Some(Size::new(16, 8))
        );
        pictures.sync(&world(Some(square(1))));
        assert_eq!(pictures.icon(&id), Some(&icon), "the same logo: kept");
        pictures.sync(&world(Some(square(2))));
        assert_ne!(pictures.icon(&id), Some(&icon), "a new one: made again");
        pictures.sync(&world(None));
        assert_eq!(pictures.icon(&id), None);
    }

    #[test]
    fn half_blocks_are_not_made_again_on_focus() {
        let id = ProjectId::new("airshell");
        let mut pictures = Pictures::default();
        pictures.sync(&world(Some(square(1))));
        let icon = pictures.icon(&id).cloned();
        pictures.remake();
        assert_eq!(pictures.icon(&id).cloned(), icon);
    }
}
