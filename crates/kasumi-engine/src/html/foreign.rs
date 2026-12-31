//! Foreign content: SVG and MathML elements in an HTML document
//! (HTML Standard §13.2.6.5 and the adjustments of §13.2.6.1).

use crate::dom::{Element, Namespace, XLINK_NAMESPACE, XML_NAMESPACE, XMLNS_NAMESPACE};

/// SVG element names that are not all lowercase, which the tokenizer made
/// them (§13.2.6.5, the table of "any other start tag").
const SVG_TAG_NAMES: &[&str] = &[
    "altGlyph",
    "altGlyphDef",
    "altGlyphItem",
    "animateColor",
    "animateMotion",
    "animateTransform",
    "clipPath",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feImage",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
    "foreignObject",
    "glyphRef",
    "linearGradient",
    "radialGradient",
    "textPath",
];

/// SVG attribute names that are not all lowercase (§13.2.6.1 "adjust SVG attributes").
const SVG_ATTRIBUTES: &[&str] = &[
    "attributeName",
    "attributeType",
    "baseFrequency",
    "baseProfile",
    "calcMode",
    "clipPathUnits",
    "diffuseConstant",
    "edgeMode",
    "filterUnits",
    "glyphRef",
    "gradientTransform",
    "gradientUnits",
    "kernelMatrix",
    "kernelUnitLength",
    "keyPoints",
    "keySplines",
    "keyTimes",
    "lengthAdjust",
    "limitingConeAngle",
    "markerHeight",
    "markerUnits",
    "markerWidth",
    "maskContentUnits",
    "maskUnits",
    "numOctaves",
    "pathLength",
    "patternContentUnits",
    "patternTransform",
    "patternUnits",
    "pointsAtX",
    "pointsAtY",
    "pointsAtZ",
    "preserveAlpha",
    "preserveAspectRatio",
    "primitiveUnits",
    "refX",
    "refY",
    "repeatCount",
    "repeatDur",
    "requiredExtensions",
    "requiredFeatures",
    "specularConstant",
    "specularExponent",
    "spreadMethod",
    "startOffset",
    "stdDeviation",
    "stitchTiles",
    "surfaceScale",
    "systemLanguage",
    "tableValues",
    "targetX",
    "targetY",
    "textLength",
    "viewBox",
    "viewTarget",
    "xChannelSelector",
    "yChannelSelector",
    "zoomAndPan",
];

/// Start tags that end foreign content: the HTML elements that are never
/// meant to be inside SVG or MathML (§13.2.6.5).
const BREAKOUT: &[&str] = &[
    "b",
    "big",
    "blockquote",
    "body",
    "br",
    "center",
    "code",
    "dd",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "hr",
    "i",
    "img",
    "li",
    "listing",
    "menu",
    "meta",
    "nobr",
    "ol",
    "p",
    "pre",
    "ruby",
    "s",
    "small",
    "span",
    "strong",
    "strike",
    "sub",
    "sup",
    "table",
    "tt",
    "u",
    "ul",
    "var",
];

fn restore_case(name: String, spellings: &[&str]) -> String {
    match spellings.iter().find(|spelling| spelling.eq_ignore_ascii_case(&name)) {
        Some(spelling) => (*spelling).to_owned(),
        None => name,
    }
}

/// A foreign element for a start tag, with the names the tokenizer lowercased
/// spelled the way SVG and MathML spell them.
pub(super) fn element(
    name: &str,
    attributes: Vec<(String, String)>,
    namespace: Namespace,
) -> Element {
    let (name, attributes) = match namespace {
        Namespace::Svg => (
            restore_case(name.to_owned(), SVG_TAG_NAMES),
            attributes
                .into_iter()
                .map(|(key, value)| (restore_case(key, SVG_ATTRIBUTES), value))
                .collect(),
        ),
        // §13.2.6.1 "adjust MathML attributes"
        Namespace::MathMl => (
            name.to_owned(),
            attributes
                .into_iter()
                .map(|(key, value)| (restore_case(key, &["definitionURL"]), value))
                .collect(),
        ),
        Namespace::Html => (name.to_owned(), attributes),
    };
    let mut element = Element::new(name, attributes);
    element.namespace = namespace;
    if namespace != Namespace::Html {
        // §13.2.6.1 "adjust foreign attributes"
        let namespaces: Vec<(String, String)> = element
            .attributes
            .iter()
            .filter_map(|(key, _)| {
                let namespace = match key.as_str() {
                    "xlink:actuate" | "xlink:arcrole" | "xlink:href" | "xlink:role"
                    | "xlink:show" | "xlink:title" | "xlink:type" => XLINK_NAMESPACE,
                    "xml:lang" | "xml:space" => XML_NAMESPACE,
                    "xmlns" | "xmlns:xlink" => XMLNS_NAMESPACE,
                    _ => return None,
                };
                Some((key.clone(), namespace.to_owned()))
            })
            .collect();
        element.attribute_namespaces = namespaces.into();
    }
    element
}

/// Whether a start tag in foreign content belongs to HTML and ends it.
pub(super) fn breaks_out(name: &str, attributes: &[(String, String)]) -> bool {
    BREAKOUT.contains(&name)
        || (name == "font"
            && attributes.iter().any(|(key, _)| ["color", "face", "size"].contains(&key.as_str())))
}

/// §13.2.6.5 "MathML text integration point".
pub(super) fn is_text_integration_point(element: &Element) -> bool {
    element.namespace == Namespace::MathMl
        && ["mi", "mo", "mn", "ms", "mtext"].contains(&element.name.as_str())
}

/// §13.2.6.5 "HTML integration point".
pub(super) fn is_html_integration_point(element: &Element) -> bool {
    match element.namespace {
        Namespace::Svg => ["foreignObject", "desc", "title"].contains(&element.name.as_str()),
        Namespace::MathMl => {
            element.name == "annotation-xml"
                && element.attribute("encoding").is_some_and(|encoding| {
                    encoding.eq_ignore_ascii_case("text/html")
                        || encoding.eq_ignore_ascii_case("application/xhtml+xml")
                })
        }
        Namespace::Html => false,
    }
}
