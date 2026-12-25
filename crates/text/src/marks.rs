//! Signs the plugin brings along: platforms, badges without a picture of their own, and what
//! bursts out of messages.

/// A small drawing on a grid of `size`.
#[derive(Debug)]
pub struct Mark {
    pub name: &'static str,
    pub size: [f32; 2],
    pub parts: &'static [Part],
    /// Another drawing for one colour; empty: the same, with some of its parts cut out.
    pub plain: &'static [Part],
}

#[derive(Debug)]
pub struct Part {
    /// `0x00RRGGBB`
    pub color: u32,
    /// In one colour: whether this part is painted or cut out.
    pub solid: bool,
    pub draw: Draw,
}

#[derive(Clone, Copy, Debug)]
pub enum Draw {
    /// An SVG path, filled…
    Fill(&'static str),
    /// …or drawn as a line this wide.
    Line(&'static str, f32),
    /// Left, top, width, height; the radius of the corners.
    Rect([f32; 4], f32),
    Circle([f32; 2], f32),
}

const fn on(color: u32, draw: Draw) -> Part {
    Part { color, solid: true, draw }
}

const fn off(color: u32, draw: Draw) -> Part {
    Part { color, solid: false, draw }
}

const fn plate(color: u32) -> Part {
    on(color, Draw::Rect([0.0, 0.0, 16.0, 16.0], 3.5))
}

const STAR: Draw = Draw::Fill("m8 2.8 1.6 3.3 3.6.5-2.6 2.5.6 3.6L8 11l-3.2 1.7.6-3.6-2.6-2.5 3.6-.5z");
/// On a grid of 24; drawn with a line around it, its corners are round.
const SOFT_STAR: &str = "M12 3.3l2.6 5.5 6 .8-4.4 4.2 1.1 6L12 16.9l-5.3 2.9 1.1-6-4.4-4.2 6-.8z";
const BADGE: [f32; 2] = [16.0, 16.0];
const WHITE: u32 = 0xFF_FFFF;

pub static MARKS: &[Mark] = &[
    Mark {
        name: "youtube",
        size: [24.0, 24.0],
        parts: &[
            on(0xFF0033, Draw::Rect([1.0, 4.5, 22.0, 15.0], 4.5)),
            off(WHITE, Draw::Fill("M9.8 8.6v6.8l5.9-3.4z")),
        ],
        plain: &[],
    },
    Mark {
        name: "twitch",
        size: [24.0, 24.0],
        parts: &[
            on(0x9146FF, Draw::Fill("M4.3 1 2 5.3v15.4h5.1V24h2.9l3.3-3.3h4.5L22 14.5V1z")),
            off(WHITE, Draw::Fill("M20 13.5l-2.9 2.9h-4.6l-3.3 3.3v-3.3H5.3V3H20z")),
            on(0x9146FF, Draw::Fill("M15.2 6.4h1.9v5.5h-1.9zm-5 0h1.9v5.5h-1.9z")),
        ],
        plain: &[],
    },
    Mark {
        name: "kick",
        size: [24.0, 24.0],
        parts: &[
            on(0x53FC18, Draw::Rect([0.0, 0.0, 24.0, 24.0], 5.0)),
            off(0x000000, Draw::Fill("M5 4h4v4h2V6h2V4h6v5h-2v2h-2v2h2v2h2v5h-6v-2h-2v-2H9v4H5z")),
        ],
        // On a disc of another colour the letter needs no plate of its own.
        plain: &[on(
            0x53FC18,
            Draw::Fill(
                "M3.25 2h5v5h2.5V4.5h2.5V2h7.5v6.25h-2.5v2.5h-2.5v2.5h2.5v2.5h2.5V22h-7.5v-2.5h-2.5V17h-2.5v5h-5z",
            ),
        )],
    },
    Mark {
        name: "broadcaster",
        size: BADGE,
        parts: &[
            plate(0xE91916),
            off(WHITE, Draw::Rect([3.0, 5.0, 7.0, 6.0], 1.2)),
            off(WHITE, Draw::Fill("M10.4 7.3 13 5.8v4.4l-2.6-1.5z")),
        ],
        plain: &[],
    },
    Mark {
        name: "moderator",
        size: BADGE,
        parts: &[
            plate(0x00AD03),
            off(WHITE, Draw::Fill("M12.5 2.5 13.5 3.5 8 9l1.2 1.2-1 1L7 10l-2.8 2.8-1-1L6 9 4.8 7.8l1-1L7 8z")),
        ],
        plain: &[],
    },
    Mark {
        name: "vip",
        size: BADGE,
        parts: &[plate(0xE005B9), off(WHITE, Draw::Fill("M5 4h6l2.5 3L8 13 2.5 7z"))],
        plain: &[],
    },
    Mark { name: "subscriber", size: BADGE, parts: &[plate(0x8205B4), off(WHITE, STAR)], plain: &[] },
    Mark { name: "member", size: BADGE, parts: &[plate(0x2BA640), off(WHITE, STAR)], plain: &[] },
    Mark { name: "founder", size: BADGE, parts: &[plate(0xE8A317), off(WHITE, STAR)], plain: &[] },
    Mark {
        name: "verified",
        size: BADGE,
        parts: &[plate(0x3B82F6), off(WHITE, Draw::Line("m4.5 8.3 2.4 2.4 4.6-5", 2.0))],
        plain: &[],
    },
    Mark {
        name: "staff",
        size: BADGE,
        parts: &[
            plate(0x374151),
            off(
                WHITE,
                Draw::Line(
                    "M10.7 5.6C10.2 4.7 9.2 4.2 8 4.2c-1.6 0-2.7.8-2.7 2 0 2.7 5.5 1.1 5.5 3.7 0 1.2-1.2 1.9-2.8 1.9-1.3 0-2.4-.5-2.9-1.5",
                    1.8,
                ),
            ),
        ],
        plain: &[],
    },
    Mark {
        name: "og",
        size: BADGE,
        parts: &[
            plate(0xF59E0B),
            off(WHITE, Draw::Line("M5 5.6a2.4 2.4 0 1 0 .01 0z", 1.6)),
            off(WHITE, Draw::Line("M13.3 6.6A2.4 2.4 0 1 0 13.5 8.4H11.6", 1.6)),
        ],
        plain: &[],
    },
    Mark {
        name: "bot",
        size: BADGE,
        parts: &[
            plate(0x6B7280),
            off(WHITE, Draw::Rect([3.5, 5.5, 9.0, 7.0], 1.6)),
            on(0x6B7280, Draw::Circle([6.3, 9.0], 1.1)),
            on(0x6B7280, Draw::Circle([9.7, 9.0], 1.1)),
            off(WHITE, Draw::Line("M8 3v2.5", 1.3)),
        ],
        plain: &[],
    },
    Mark {
        name: "gifter",
        size: BADGE,
        parts: &[
            plate(0xEC4899),
            off(WHITE, Draw::Rect([3.5, 7.5, 9.0, 5.5], 0.8)),
            off(WHITE, Draw::Rect([3.0, 5.0, 10.0, 2.6], 0.6)),
            on(0xEC4899, Draw::Fill("M7.3 5h1.4v8H7.3z")),
        ],
        plain: &[],
    },
    Mark {
        name: "heart",
        size: [24.0, 24.0],
        parts: &[on(
            0xFF4D6D,
            Draw::Fill("M12 21.2S2.6 15.6 2.6 8.9A5.2 5.2 0 0 1 12 5.8a5.2 5.2 0 0 1 9.4 3.1c0 6.7-9.4 12.3-9.4 12.3z"),
        )],
        plain: &[],
    },
    Mark {
        name: "star",
        size: [24.0, 24.0],
        parts: &[on(
            0xFFD23F,
            Draw::Fill("M12 1.8l3.1 6.5 7.1.9-5.2 4.9 1.3 7.1L12 17.7l-6.3 3.5 1.3-7.1-5.2-4.9 7.1-.9z"),
        )],
        plain: &[],
    },
    Mark {
        name: "spark",
        size: [24.0, 24.0],
        parts: &[on(
            0xFFFFFF,
            Draw::Fill("M12 1c.9 7 3.1 10.1 11 11-7.9.9-10.1 4-11 11-.9-7-3.1-10.1-11-11 7.9-.9 10.1-4 11-11z"),
        )],
        plain: &[],
    },
    // What drifts through the picture.
    Mark {
        name: "flake",
        size: [24.0, 24.0],
        parts: &[
            on(
                0xFFFFFF,
                Draw::Line(
                    "M12 12L12 1.6M12 12L21.01 6.8M12 12L21.01 17.2M12 12L12 22.4M12 12L2.99 17.2M12 12L2.99 6.8",
                    1.7,
                ),
            ),
            on(
                0xFFFFFF,
                Draw::Line(
                    "M10 5.2L12 7.7L14 5.2M10.16 2.5L12 4.8L13.84 2.5M16.89 6.87L15.72 9.85L18.89 10.33M19.31 5.66L18.24 8.4L21.15 8.84M18.89 13.67L15.72 14.15L16.89 17.13M21.15 15.16L18.24 15.6L19.31 18.34M14 18.8L12 16.3L10 18.8M13.84 21.5L12 19.2L10.16 21.5M7.11 17.13L8.28 14.15L5.11 13.67M4.69 18.34L5.76 15.6L2.85 15.16M5.11 10.33L8.28 9.85L7.11 6.87M2.85 8.84L5.76 8.4L4.69 5.66",
                    1.3,
                ),
            ),
        ],
        plain: &[],
    },
    Mark {
        name: "petal",
        size: [24.0, 24.0],
        parts: &[on(
            0xFFB7D0,
            Draw::Fill(
                "M12 22.4C5.8 18 3.6 12.2 5 7.2 6 3.8 8.8 1.6 10.6 1.8L12 4.7l1.4-2.9C15.2 1.6 18 3.8 19 7.2c1.4 5-.8 10.8-7 15.2z",
            ),
        )],
        plain: &[],
    },
    Mark {
        name: "leaf",
        size: [24.0, 24.0],
        parts: &[
            on(
                0xE8862E,
                Draw::Fill(
                    "M12 1.2c1 3.2 3.4 4.6 5.6 7.2 2.6 3.1 2.7 7.2.2 9.6-1.6 1.5-3.7 1.9-5.8 1.7-2.1.2-4.2-.2-5.8-1.7-2.5-2.4-2.4-6.5.2-9.6C8.6 5.8 11 4.4 12 1.2z",
                ),
            ),
            on(0xE8862E, Draw::Line("M12 18.5v4.6", 1.5)),
            off(
                0x9A4E12,
                Draw::Line("M12 7v11.6M12 12.4l3.2-2.8M12 15.8l3.6-2.9M12 12.4 8.8 9.6M12 15.8l-3.6-2.9", 0.9),
            ),
        ],
        plain: &[],
    },
    Mark {
        name: "bat",
        size: [24.0, 24.0],
        parts: &[on(
            0x2A2140,
            Draw::Fill(
                "M12 8.6c.5-.8.7-1.6.7-2.5l1 1h.8l.9-1c.1 1 .2 1.7.5 2.3 1.2-.8 2-1.9 2.3-3.4 2.8 1.3 4.7 4.3 5 8.2-1.5-.9-2.9-.8-4 .2-.9-.9-2.1-.8-3.1.5-1.6-.2-2.9 1.2-4.1 4.7-1.2-3.5-2.5-4.9-4.1-4.7-1-1.3-2.2-1.4-3.1-.5-1.1-1-2.5-1.1-4-.2.3-3.9 2.2-6.9 5-8.2.3 1.5 1.1 2.6 2.3 3.4.3-.6.4-1.3.5-2.3l.9 1h.8l1-1c0 .9.2 1.7.7 2.5z",
            ),
        )],
        plain: &[],
    },
    Mark {
        name: "coin",
        size: [24.0, 24.0],
        parts: &[
            on(0xE09A1A, Draw::Circle([12.0, 12.0], 11.0)),
            on(0xFFD23F, Draw::Circle([12.0, 12.0], 8.8)),
            off(0xE09A1A, Draw::Fill("M12 6.2l1.8 3.7 4 .5-2.9 2.8.7 4L12 15.2l-3.6 2 .7-4-2.9-2.8 4-.5z")),
        ],
        plain: &[],
    },
    // What happened: see `streamchat_stage::design::EventClass`.
    Mark {
        name: "event-paid",
        size: [24.0, 24.0],
        parts: &[
            on(0xFFC53D, Draw::Circle([12.0, 12.0], 10.5)),
            off(
                0x6B3F00,
                Draw::Fill(
                    "M12 17.8s-5.6-3.3-5.6-7.2a3.1 3.1 0 0 1 5.6-1.9 3.1 3.1 0 0 1 5.6 1.9c0 3.9-5.6 7.2-5.6 7.2z",
                ),
            ),
        ],
        plain: &[],
    },
    Mark {
        name: "event-subs",
        size: [24.0, 24.0],
        parts: &[on(0xA970FF, Draw::Fill(SOFT_STAR)), on(0xA970FF, Draw::Line(SOFT_STAR, 2.0))],
        plain: &[],
    },
    Mark {
        name: "event-gifts",
        size: [24.0, 24.0],
        parts: &[
            on(0xFF6FB5, Draw::Rect([2.4, 7.2, 19.2, 4.8], 1.3)),
            on(0xFF6FB5, Draw::Rect([4.0, 13.2, 16.0, 8.6], 1.7)),
            on(
                0xFF6FB5,
                Draw::Line("M12 7C10.7 3.5 6.5 2.5 6.5 5 6.5 6.7 9 7 12 7c3 0 5.5-.3 5.5-2 0-2.5-4.2-1.5-5.5 2z", 1.9),
            ),
            off(0xFFFFFF, Draw::Rect([10.9, 7.2, 2.2, 14.6], 0.0)),
        ],
        plain: &[],
    },
    Mark {
        name: "event-raids",
        size: [24.0, 24.0],
        parts: &[
            on(0x4DA3FF, Draw::Circle([9.0, 8.2], 3.9)),
            on(
                0x4DA3FF,
                Draw::Fill(
                    "M1.7 19.5c0-3.9 3.2-6.2 7.3-6.2s7.3 2.3 7.3 6.2c0 .7-.6 1.3-1.3 1.3H3c-.7 0-1.3-.6-1.3-1.3z",
                ),
            ),
            on(
                0x4DA3FF,
                Draw::Fill(
                    "M14.9 11.9c.5.2 1 .3 1.6.3 2 0 3.6-1.6 3.6-3.6S18.5 5 16.5 5c-.6 0-1.1.1-1.6.3.6 1 .9 1.9.9 2.9s-.3 2.5-.9 3.7z",
                ),
            ),
            on(
                0x4DA3FF,
                Draw::Fill(
                    "M18 20.8h3c.7 0 1.3-.6 1.3-1.3 0-3.2-2.3-5.4-5.5-5.9 1.1 1.5 1.7 3.4 1.7 5.9 0 .5-.2.9-.5 1.3z",
                ),
            ),
        ],
        plain: &[],
    },
    Mark {
        name: "event-rewards",
        size: [24.0, 24.0],
        parts: &[
            on(
                0x2DD4BF,
                Draw::Fill(
                    "M7 3.8h10c.4 0 .8.2 1 .5l3.6 4.9c.3.5.3 1.1-.1 1.5l-8.6 9.7c-.5.6-1.3.6-1.8 0L2.5 10.7c-.4-.4-.4-1-.1-1.5L6 4.3c.2-.3.6-.5 1-.5z",
                ),
            ),
            off(0xFFFFFF, Draw::Line("M3 9.7h18", 1.3)),
            off(0xFFFFFF, Draw::Line("M8.3 9.7 12 17.5l3.7-7.8L12 5z", 1.2)),
        ],
        plain: &[],
    },
    Mark {
        name: "event-notices",
        size: [24.0, 24.0],
        parts: &[on(
            0xFFB020,
            Draw::Fill(
                "M3 9.7v4.6c0 .7.6 1.3 1.3 1.3h2.3l1.3 4.1c.2.6.7.9 1.3.9h.9c.9 0 1.5-.9 1.3-1.7l-1-3.3h1l7.2 3.7c.9.4 1.9-.2 1.9-1.2V5.9c0-1-1-1.6-1.9-1.2l-7.2 3.7H4.3C3.6 8.4 3 9 3 9.7z",
            ),
        )],
        plain: &[],
    },
];

pub fn find(name: &str) -> Option<&'static Mark> {
    // Twitch and Kick have several badges for the same thing.
    let name = match name {
        "sub_gifter" | "sub-gifter" | "gift" => "gifter",
        "sub" => "subscriber",
        other => other,
    };
    MARKS.iter().find(|m| m.name == name)
}
