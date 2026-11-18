//! What the app ships that is not its own, each with its licence, for Settings › About: the Word editor's fonts
//! (S090), the window's own fonts and the libraries the 3D graph bundles (S302). The list is the core's; the
//! window draws it as given and adds none of its own.

use cc_ipc::{NoticeGroupView, NoticeView};

/// A licence text of the editor's fonts, as our fork's fonts package carries it.
macro_rules! font_licence {
    ($file:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../third_party/eigenpal-base/packages/fonts/licenses/",
            $file
        ))
    };
}

/// A library's licence text, copied from its package into `apps/desktop/licences` (a test holds the copy to the
/// package while the window's packages are installed).
macro_rules! library_licence {
    ($file:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/licences/", $file))
    };
}

const OFL: &str = "SIL Open Font Licence 1.1";

/// The fonts the Word editor ships, as our fork's fonts package carries them: name, licence, text.
const EDITOR_FONTS: &[(&str, &str, &str)] = &[
    ("Caladea", OFL, font_licence!("OFL-Caladea.txt")),
    ("Carlito", OFL, font_licence!("OFL-Carlito.txt")),
    (
        "Liberation Mono",
        OFL,
        font_licence!("LICENSE-Liberation.txt"),
    ),
    (
        "Liberation Sans",
        OFL,
        font_licence!("LICENSE-Liberation.txt"),
    ),
    (
        "Liberation Serif",
        OFL,
        font_licence!("LICENSE-Liberation.txt"),
    ),
    ("Selawik", OFL, font_licence!("OFL-Selawik.txt")),
    (
        "TeX Gyre Adventor",
        "GUST Font Licence",
        font_licence!("GUST-FONT-LICENSE.txt"),
    ),
];

/// The window's own fonts (S293), all under the one licence text bundled beside them.
const WINDOW_FONTS_LICENCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../ui/src/fonts/OFL.txt"
));

/// The window's own fonts: name and copyright line, as `OFL.txt` and `NOTICE` give them.
const WINDOW_FONTS: &[(&str, &str)] = &[
    (
        "Inter",
        "Copyright 2016 The Inter Project Authors (https://github.com/rsms/inter)",
    ),
    (
        "Space Grotesk",
        "Copyright 2020 The Space Grotesk Project Authors (https://github.com/floriankarsten/space-grotesk)",
    ),
    (
        "IBM Plex Mono",
        "Copyright © 2017 IBM Corp. with Reserved Font Name \"Plex\"",
    ),
];

const MIT: &str = "MIT Licence";
const ISC: &str = "ISC Licence";
const BSD3: &str = "BSD 3-Clause Licence";

/// The libraries the 3D graph bundles, as the window's build puts them in (the 3D view's part of the bundle,
/// with the three small d3 modules it shares with the 2D view): package, licence, copyright line, text. The
/// licence is the package's own `license`, and the text its own licence file.
pub(crate) const LIBRARIES: &[(&str, &str, Option<&str>, &str)] = &[
    (
        "three",
        MIT,
        Some("Copyright © 2010-2026 three.js authors"),
        library_licence!("three.txt"),
    ),
    (
        "three-spritetext",
        MIT,
        Some("Copyright (c) 2018 Vasco Asturiano"),
        library_licence!("three-spritetext.txt"),
    ),
    (
        "react-force-graph-3d",
        MIT,
        None,
        library_licence!("react-force-graph-3d.txt"),
    ),
    (
        "3d-force-graph",
        MIT,
        Some("Copyright (c) 2017 Vasco Asturiano"),
        library_licence!("3d-force-graph.txt"),
    ),
    (
        "three-forcegraph",
        MIT,
        Some("Copyright (c) 2017 Vasco Asturiano"),
        library_licence!("three-forcegraph.txt"),
    ),
    (
        "three-render-objects",
        MIT,
        Some("Copyright (c) 2018 Vasco Asturiano"),
        library_licence!("three-render-objects.txt"),
    ),
    (
        "@babel/runtime",
        MIT,
        Some("Copyright (c) 2014-present Sebastian McKenzie and other contributors"),
        library_licence!("babel-runtime.txt"),
    ),
    (
        "@tweenjs/tween.js",
        MIT,
        Some("Copyright (c) 2010-2012 Tween.js authors."),
        library_licence!("tweenjs-tween.js.txt"),
    ),
    (
        "accessor-fn",
        MIT,
        Some("Copyright (c) 2017 Vasco Asturiano"),
        library_licence!("accessor-fn.txt"),
    ),
    (
        "d3-array",
        ISC,
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-array.txt"),
    ),
    (
        "d3-binarytree",
        MIT,
        Some("Copyright (c) 2017 Vasco Asturiano"),
        library_licence!("d3-binarytree.txt"),
    ),
    (
        "d3-color",
        ISC,
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-color.txt"),
    ),
    (
        "d3-dispatch",
        ISC,
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-dispatch.txt"),
    ),
    (
        "d3-force-3d",
        MIT,
        Some("Copyright (c) 2017 Vasco Asturiano"),
        library_licence!("d3-force-3d.txt"),
    ),
    (
        "d3-interpolate",
        ISC,
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-interpolate.txt"),
    ),
    (
        "d3-octree",
        MIT,
        Some("Copyright (c) 2017 Vasco Asturiano"),
        library_licence!("d3-octree.txt"),
    ),
    (
        "d3-quadtree",
        ISC,
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-quadtree.txt"),
    ),
    (
        "d3-scale",
        ISC,
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-scale.txt"),
    ),
    (
        "d3-scale-chromatic",
        "ISC Licence; ColorBrewer's colour schemes under the Apache Licence 2.0",
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-scale-chromatic.txt"),
    ),
    (
        "d3-selection",
        ISC,
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-selection.txt"),
    ),
    (
        "d3-timer",
        ISC,
        Some("Copyright 2010-2026 Mike Bostock"),
        library_licence!("d3-timer.txt"),
    ),
    (
        "data-bind-mapper",
        MIT,
        Some("Copyright (c) 2024 Vasco Asturiano"),
        library_licence!("data-bind-mapper.txt"),
    ),
    (
        "float-tooltip",
        MIT,
        Some("Copyright (c) 2022 Vasco Asturiano"),
        library_licence!("float-tooltip.txt"),
    ),
    (
        "jerrypick",
        MIT,
        Some("Copyright (c) 2019 Vasco Asturiano"),
        library_licence!("jerrypick.txt"),
    ),
    (
        "kapsule",
        MIT,
        Some("Copyright (c) 2017 Vasco Asturiano"),
        library_licence!("kapsule.txt"),
    ),
    (
        "lodash-es",
        MIT,
        Some("Copyright OpenJS Foundation and other contributors"),
        library_licence!("lodash-es.txt"),
    ),
    (
        "ngraph.events",
        BSD3,
        Some("Copyright (c) 2013-2025 Andrei Kashcha"),
        library_licence!("ngraph.events.txt"),
    ),
    (
        "ngraph.forcelayout",
        BSD3,
        Some("Copyright (c) 2013 - 2022, Andrei Kashcha"),
        library_licence!("ngraph.forcelayout.txt"),
    ),
    (
        "ngraph.graph",
        BSD3,
        Some("Copyright (c) 2013 - 2026, Andrei Kashcha"),
        library_licence!("ngraph.graph.txt"),
    ),
    (
        "ngraph.merge",
        MIT,
        Some("Copyright (c) 2013-2019 Andrei Kashcha"),
        library_licence!("ngraph.merge.txt"),
    ),
    (
        "ngraph.random",
        BSD3,
        Some("Copyright (c) 2013-2025, Andrei Kashcha"),
        library_licence!("ngraph.random.txt"),
    ),
    (
        "polished",
        MIT,
        Some("Copyright (c) 2016-Present Brian Hough and Maximilian Stoiber"),
        library_licence!("polished.txt"),
    ),
    (
        "preact",
        MIT,
        Some("Copyright (c) 2015-present Jason Miller"),
        library_licence!("preact.txt"),
    ),
    (
        "prop-types",
        MIT,
        Some("Copyright (c) 2013-present, Facebook, Inc."),
        library_licence!("prop-types.txt"),
    ),
    (
        "react-kapsule",
        MIT,
        Some("Copyright (c) 2017 Vasco Asturiano"),
        library_licence!("react-kapsule.txt"),
    ),
    (
        "tinycolor2",
        MIT,
        Some("Copyright (c), Brian Grinstead, http://briangrinstead.com"),
        library_licence!("tinycolor2.txt"),
    ),
];

/// About's list, in its order: the editor's fonts, the window's fonts, the 3D graph's libraries.
pub fn notices() -> Vec<NoticeGroupView> {
    vec![
        NoticeGroupView {
            heading: "The Word editor's fonts, each under its own licence".into(),
            notices: EDITOR_FONTS
                .iter()
                .map(|(name, licence, text)| NoticeView {
                    name: (*name).into(),
                    licence: (*licence).into(),
                    copyright: None,
                    text: (*text).into(),
                })
                .collect(),
        },
        NoticeGroupView {
            heading: "The window's fonts, under the SIL Open Font Licence 1.1".into(),
            notices: WINDOW_FONTS
                .iter()
                .map(|(name, copyright)| NoticeView {
                    name: (*name).into(),
                    licence: OFL.into(),
                    copyright: Some((*copyright).into()),
                    text: WINDOW_FONTS_LICENCE.into(),
                })
                .collect(),
        },
        NoticeGroupView {
            heading: "The 3D graph's libraries, each under its own licence".into(),
            notices: LIBRARIES
                .iter()
                .map(|(name, licence, copyright, text)| NoticeView {
                    name: (*name).into(),
                    licence: (*licence).into(),
                    copyright: copyright.map(Into::into),
                    text: (*text).into(),
                })
                .collect(),
        },
    ]
}

#[cfg(test)]
mod tests;
