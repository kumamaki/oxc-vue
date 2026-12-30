//! HTML / SVG / MathML tag tables shared across native `oxc_vue` rules.

use phf::{Set, phf_set};

/// Standard HTML element tag names (lowercase).
pub static HTML_TAGS: Set<&'static str> = phf_set! {
    "html", "body", "base", "head", "link", "meta", "style", "title", "address", "article",
    "aside", "footer", "header", "hgroup", "h1", "h2", "h3", "h4", "h5", "h6", "nav", "section",
    "div", "dd", "dl", "dt", "figcaption", "figure", "picture", "hr", "img", "li", "main", "ol",
    "p", "pre", "ul", "a", "b", "abbr", "bdi", "bdo", "br", "cite", "code", "data", "dfn", "em",
    "i", "kbd", "mark", "q", "rp", "rt", "ruby", "s", "samp", "small", "span", "strong", "sub",
    "sup", "time", "u", "var", "wbr", "area", "audio", "map", "track", "video", "embed", "object",
    "param", "source", "canvas", "script", "noscript", "del", "ins", "caption", "col", "colgroup",
    "table", "thead", "tbody", "td", "th", "tr", "button", "datalist", "fieldset", "form", "input",
    "label", "legend", "meter", "optgroup", "option", "output", "progress", "select", "textarea",
    "details", "dialog", "menu", "summary", "template", "blockquote", "iframe", "tfoot", "search",
    "slot", "acronym", "applet", "basefont", "bgsound", "big", "blink", "center", "dir", "font",
    "frame", "frameset", "isindex", "keygen", "listing", "marquee", "menuitem", "multicol",
    "nextid", "nobr", "noembed", "noframes", "plaintext", "rb", "rtc", "spacer", "strike", "tt",
    "xmp",
};

/// HTML void elements (self-closing without an end tag).
pub static VOID_TAGS: Set<&'static str> = phf_set! {
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
};

/// Standard SVG element tag names.
pub static SVG_TAGS: Set<&'static str> = phf_set! {
    "svg", "animate", "animateMotion", "animateTransform", "circle", "clipPath", "color-profile",
    "defs", "desc", "discard", "ellipse", "feBlend", "feColorMatrix", "feComponentTransfer",
    "feComposite", "feConvolveMatrix", "feDiffuseLighting", "feDisplacementMap", "feDistantLight",
    "feDropShadow", "feFlood", "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur",
    "feImage", "feMerge", "feMergeNode", "feMorphology", "feOffset", "fePointLight",
    "feSpecularLighting", "feSpotLight", "feTile", "feTurbulence", "filter", "foreignObject", "g",
    "hatch", "hatchpath", "image", "line", "linearGradient", "marker", "mask", "mesh", "meshgradient",
    "meshpatch", "meshrow", "metadata", "mpath", "path", "pattern", "polygon", "polyline",
    "radialGradient", "rect", "set", "solidcolor", "stop", "switch", "symbol", "text", "textPath",
    "title", "tspan", "unknown", "use", "view",
};

/// Standard MathML element tag names.
pub static MATHML_TAGS: Set<&'static str> = phf_set! {
    "annotation", "annotation-xml", "maction", "maligngroup", "malignmark", "math", "menclose",
    "merror", "mfenced", "mfrac", "mglyph", "mi", "mlabeledtr", "mlongdiv", "mmultiscripts", "mn",
    "mo", "mover", "mpadded", "mphantom", "mprescripts", "mroot", "mrow", "ms", "mscarries",
    "mscarry", "msgroup", "msline", "mspace", "msqrt", "msrow", "mstack", "mstyle", "msub",
    "msubsup", "msup", "mtable", "mtd", "mtext", "mtr", "munder", "munderover", "none",
    "semantics",
};

/// Deprecated HTML element tag names (mirrors `eslint-plugin-vue`'s `deprecated-html-elements.json`).
pub static DEPRECATED_HTML_TAGS: Set<&'static str> = phf_set! {
    "acronym", "applet", "basefont", "bgsound", "big", "blink", "center", "dir", "font", "frame",
    "frameset", "isindex", "keygen", "listing", "marquee", "menuitem", "multicol", "nextid",
    "nobr", "noembed", "noframes", "param", "plaintext", "rb", "rtc", "spacer", "strike", "tt",
    "xmp",
};

/// Vue 2 & Vue 3 built-in component tag names.
pub static VUE_BUILTIN_COMPONENTS: Set<&'static str> = phf_set! {
    "template", "slot", "component", "Component", "transition", "Transition", "transition-group",
    "TransitionGroup", "keep-alive", "KeepAlive", "teleport", "Teleport", "suspense", "Suspense",
};

/// Raw-text / RCDATA HTML elements whose contents are not parsed as nested tags.
pub static RAW_TEXT_TAGS: Set<&'static str> = phf_set! {
    "script", "style", "textarea", "title",
};

pub fn is_html_tag(tag: &str) -> bool {
    HTML_TAGS.contains(tag)
}

pub fn is_deprecated_html_tag(tag: &str) -> bool {
    DEPRECATED_HTML_TAGS.contains(tag)
}

pub fn is_void_tag(tag: &str) -> bool {
    VOID_TAGS.contains(tag)
}

pub fn is_platform_tag(tag: &str) -> bool {
    HTML_TAGS.contains(tag) || SVG_TAGS.contains(tag) || MATHML_TAGS.contains(tag)
}

pub fn is_reserved_component_tag(tag: &str) -> bool {
    HTML_TAGS.contains(tag)
        || DEPRECATED_HTML_TAGS.contains(tag)
        || SVG_TAGS.contains(tag)
        || VUE_BUILTIN_COMPONENTS.contains(tag)
}
