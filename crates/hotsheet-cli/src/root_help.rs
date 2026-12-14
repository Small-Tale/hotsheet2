//! HS2-8G46MJ: group root help using the command metadata Clap already owns.

use std::fmt::Write as _;

use clap::{Command as CommandDefinition, Error, builder::StyledStr, error::ErrorKind};

// Commands with the same area sort by name in that area's help section.
pub const STORES: usize = 1_000;
pub const TICKETS: usize = 2_000;
pub const PROVIDERS: usize = 3_000;
pub const AI_TOOLS: usize = 4_000;
pub const COORDINATION: usize = 5_000;
pub const HOST: usize = 6_000;
pub const REPORTS: usize = 7_000;

const AREAS: [(usize, &str); 7] = [
    (STORES, "Projects and ticket stores"),
    (TICKETS, "Tickets and planning"),
    (PROVIDERS, "Providers and accounts"),
    (AI_TOOLS, "AI tools and terminals"),
    (COORDINATION, "Claims and coordination"),
    (HOST, "Hosts and notifications"),
    (REPORTS, "Activity and reports"),
];

pub fn is_root_help(root: &mut CommandDefinition, error: &Error) -> bool {
    if !matches!(
        error.kind(),
        ErrorKind::DisplayHelp | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
    ) {
        return false;
    }
    // Compare with Clap's own renderer after parsing has resolved the binary name.
    // A child's help uses its own usage and options and keeps the original response.
    let rendered = error.render();
    rendered == root.render_help() || rendered == root.render_long_help()
}

pub fn grouped(root: CommandDefinition) -> CommandDefinition {
    // Build only the presentation copy, so Clap still sees raw argv before it assigns the
    // real command tree's binary name. Building also supplies Clap's generated help command.
    let mut catalog = root.clone();
    catalog.build();
    let visible = || {
        catalog
            .get_subcommands()
            .filter(|command| !command.is_hide_set())
    };
    let mut sections = StyledStr::new();
    for (area, heading) in AREAS {
        append_section(
            &mut sections,
            &catalog,
            heading,
            visible().filter(|command| command.get_display_order() == area),
        );
    }
    append_section(
        &mut sections,
        &catalog,
        "Help and other commands",
        visible().filter(|command| {
            !AREAS
                .iter()
                .any(|(area, _)| *area == command.get_display_order())
        }),
    );
    // Clap expands the normal usage and options for the root and renders its own short and
    // long subcommand help. The root currently shares one list for all help spellings.
    root.help_template("{before-help}{about-with-newline}\n{usage-heading} {usage}{after-help}\n\nOptions:\n{options}")
        .after_help(sections)
}

fn append_section<'a>(
    sections: &mut StyledStr,
    catalog: &CommandDefinition,
    heading: &'static str,
    commands: impl Iterator<Item = &'a CommandDefinition>,
) {
    let mut commands = commands.peekable();
    if commands.peek().is_none() {
        return;
    }
    let mut view = CommandDefinition::new("help-section")
        .disable_help_flag(true)
        .disable_help_subcommand(true)
        .styles(catalog.get_styles().clone())
        .help_template("{subcommands}")
        .subcommands(commands.cloned());
    if *sections != StyledStr::new() {
        sections.push_str("\n\n");
    }
    let style = catalog.get_styles().get_header();
    writeln!(sections, "{style}{heading}:{style:#}").expect("writing styled help text to memory");
    sections.push_str(view.render_help().ansi().to_string().trim_end_matches('\n'));
}
