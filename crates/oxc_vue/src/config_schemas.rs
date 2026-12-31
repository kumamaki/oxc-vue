//! Typed JSON Schema definitions for all 81 configurable `oxc_vue` rules.
//!
//! Referenced by `declare_oxc_lint!(..., config = oxc_vue::config_schemas::...)`
//! in `oxc_linter` so `npm/oxlint/configuration_schema.json` and
//! `apps/oxlint/src-js/package/config.generated.ts` include full typed options.
//! Under default builds (without `feature = "ruledocs"`), these types are only
//! referenced in compile-time `PhantomData` checks and emit zero runtime code.

use std::{collections::BTreeMap, num::NonZeroU32};

#[cfg(feature = "ruledocs")]
use schemars::{
    JsonSchema, SchemaGenerator,
    schema::{ArrayValidation, InstanceType, Schema, SchemaObject},
};
use serde::Deserialize;

#[cfg(feature = "ruledocs")]
fn variadic_array_schema<T: JsonSchema>(
    generator: &mut SchemaGenerator,
    unique_items: bool,
) -> Schema {
    Schema::Object(SchemaObject {
        instance_type: Some(InstanceType::Array.into()),
        array: Some(Box::new(ArrayValidation {
            additional_items: Some(Box::new(generator.subschema_for::<T>())),
            unique_items: unique_items.then_some(true),
            ..Default::default()
        })),
        ..Default::default()
    })
}

macro_rules! variadic_schema_type {
    ($name:ident, $item:ty, unique = $unique:expr) => {
        #[derive(Debug, Default, Clone)]
        pub struct $name;

        #[cfg(feature = "ruledocs")]
        impl JsonSchema for $name {
            fn schema_name() -> String {
                stringify!($name).to_string()
            }

            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                variadic_array_schema::<$item>(generator, $unique)
            }
        }
    };
}

// ---------------------------------------------------------------------------
// Shared building blocks
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum AlwaysNever {
    #[default]
    Always,
    Never,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum NeverAlways {
    Always,
    #[default]
    Never,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum SameNameShorthandMode {
    Always,
    Never,
    #[default]
    Ignore,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum NullableString {
    String(String),
    Null(()),
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct TrueOnly;

#[cfg(feature = "ruledocs")]
impl JsonSchema for TrueOnly {
    fn schema_name() -> String {
        "TrueOnly".to_string()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        Schema::Object(SchemaObject {
            const_value: Some(serde_json::Value::Bool(true)),
            ..Default::default()
        })
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum AlwaysNeverAny {
    #[default]
    Always,
    Never,
    Any,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum AlwaysNeverIgnore {
    #[default]
    Always,
    Never,
    Ignore,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum ShorthandLongform {
    #[default]
    Shorthand,
    Longform,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum StringOrStringList {
    Single(String),
    List(Vec<String>),
}

// ---------------------------------------------------------------------------
// 1. attribute-hyphenation
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct AttributeHyphenationOptions {
    pub ignore: Vec<String>,
    pub ignore_tags: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct AttributeHyphenationConfig(AlwaysNever, AttributeHyphenationOptions);

// ---------------------------------------------------------------------------
// 2. attributes-order
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AttributeOrderGroup {
    Definition,
    ListRendering,
    Conditionals,
    RenderModifiers,
    Global,
    Unique,
    Slot,
    TwoWayBinding,
    OtherDirectives,
    OtherAttr,
    AttrStatic,
    AttrDynamic,
    AttrShorthandBool,
    Events,
    Content,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum AttributeOrderEntry {
    Single(AttributeOrderGroup),
    Group(Vec<AttributeOrderGroup>),
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct AttributesOrderConfig {
    pub order: Vec<AttributeOrderEntry>,
    pub alphabetical: bool,
    pub sort_line_length: bool,
    pub ignore_v_bind_object: bool,
}

// ---------------------------------------------------------------------------
// 3. block-lang
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct BlockLangEntry {
    pub lang: Option<StringOrStringList>,
    pub allow_no_lang: bool,
    pub required: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
pub struct BlockLangConfig(pub BTreeMap<String, BlockLangEntry>);

// ---------------------------------------------------------------------------
// 4. block-order
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct BlockOrderConfig {
    pub order: Vec<StringOrStringList>,
}

// ---------------------------------------------------------------------------
// 5. camelcase
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct CamelcaseConfig {
    pub ignore_destructuring: bool,
    pub ignore_imports: bool,
    pub ignore_globals: bool,
    pub properties: AlwaysNever,
    pub allow: Vec<String>,
}

// ---------------------------------------------------------------------------
// 6. component-api-style
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum ComponentApiStyleKind {
    ScriptSetup,
    Composition,
    Options,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
pub struct ComponentApiStyleConfig(pub Vec<ComponentApiStyleKind>);

// ---------------------------------------------------------------------------
// 7. component-name-in-template-casing
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
pub enum TemplateComponentCasing {
    #[default]
    PascalCase,
    #[serde(rename = "kebab-case")]
    KebabCase,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ComponentNameInTemplateCasingOptions {
    pub globals: Vec<String>,
    pub ignores: Vec<String>,
    pub registered_components_only: bool,
}

impl Default for ComponentNameInTemplateCasingOptions {
    fn default() -> Self {
        Self { globals: Vec::new(), ignores: Vec::new(), registered_components_only: true }
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct ComponentNameInTemplateCasingConfig(
    TemplateComponentCasing,
    ComponentNameInTemplateCasingOptions,
);

// ---------------------------------------------------------------------------
// 8. custom-event-name-casing
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
pub enum CustomEventCasing {
    #[default]
    #[serde(rename = "camelCase")]
    CamelCase,
    #[serde(rename = "kebab-case")]
    KebabCase,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct CustomEventNameCasingOptions {
    pub ignores: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct CustomEventNameCasingConfig(CustomEventCasing, CustomEventNameCasingOptions);

// ---------------------------------------------------------------------------
// 9. define-macros-order
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct DefineMacrosOrderConfig {
    pub order: Vec<String>,
    pub define_expose_last: bool,
}

// ---------------------------------------------------------------------------
// 10. dot-notation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct DotNotationConfig {
    pub allow_keywords: bool,
    pub allow_pattern: Option<String>,
}

impl Default for DotNotationConfig {
    fn default() -> Self {
        Self { allow_keywords: true, allow_pattern: None }
    }
}

// ---------------------------------------------------------------------------
// 11. enforce-style-attribute
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum StyleAttributeKind {
    Plain,
    Scoped,
    Module,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct EnforceStyleAttributeConfig {
    pub allow: Vec<StyleAttributeKind>,
}

// ---------------------------------------------------------------------------
// 12. eqeqeq
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum EqeqeqAlways {
    #[default]
    Always,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum EqeqeqSmart {
    Smart,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct EqeqeqOptions {
    pub null: AlwaysNeverIgnore,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum EqeqeqConfig {
    Always(EqeqeqAlways, #[serde(default)] EqeqeqOptions),
    Smart(EqeqeqSmart),
}

// ---------------------------------------------------------------------------
// 13. html-button-has-type
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct HtmlButtonHasTypeConfig {
    pub button: bool,
    pub submit: bool,
    pub reset: bool,
}

impl Default for HtmlButtonHasTypeConfig {
    fn default() -> Self {
        Self { button: true, submit: true, reset: true }
    }
}

// ---------------------------------------------------------------------------
// 14. html-quotes
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum HtmlQuoteStyle {
    #[default]
    Double,
    Single,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct HtmlQuotesOptions {
    pub avoid_escape: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct HtmlQuotesConfig(HtmlQuoteStyle, HtmlQuotesOptions);

// ---------------------------------------------------------------------------
// 15. html-self-closing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct HtmlSelfClosingHtml {
    pub normal: AlwaysNeverAny,
    pub void: AlwaysNeverAny,
    pub component: AlwaysNeverAny,
}

impl Default for HtmlSelfClosingHtml {
    fn default() -> Self {
        Self {
            normal: AlwaysNeverAny::Always,
            void: AlwaysNeverAny::Never,
            component: AlwaysNeverAny::Always,
        }
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct HtmlSelfClosingConfig {
    pub html: HtmlSelfClosingHtml,
    pub svg: AlwaysNeverAny,
    pub math: AlwaysNeverAny,
}

// ---------------------------------------------------------------------------
// 16. match-component-file-name
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct MatchComponentFileNameConfig {
    pub extensions: Vec<String>,
    pub should_match_case: bool,
}

// ---------------------------------------------------------------------------
// 17. max-lines-per-block
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct MaxLinesPerBlockConfig {
    pub style: Option<u32>,
    pub template: Option<u32>,
    pub script: Option<u32>,
    pub skip_blank_lines: bool,
}

// ---------------------------------------------------------------------------
// 18. max-template-depth
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaxTemplateDepthConfig {
    pub max_depth: NonZeroU32,
}

// ---------------------------------------------------------------------------
// 19. multi-word-component-names
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct MultiWordComponentNamesConfig {
    pub ignores: Vec<String>,
}

// ---------------------------------------------------------------------------
// 20. mustache-interpolation-spacing
// ---------------------------------------------------------------------------

pub type MustacheInterpolationSpacingConfig = AlwaysNever;

// ---------------------------------------------------------------------------
// 21. no-bare-strings-in-template
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoBareStringsInTemplateConfig {
    pub allowlist: Vec<String>,
    pub attributes: BTreeMap<String, Vec<String>>,
    pub directives: Vec<String>,
}

// ---------------------------------------------------------------------------
// 22. no-child-content
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoChildContentConfig {
    pub additional_directives: Vec<String>,
}

// ---------------------------------------------------------------------------
// 23. no-console
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoConsoleConfig {
    pub allow: Vec<String>,
}

// ---------------------------------------------------------------------------
// 24. no-constant-condition
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum CheckLoopsMode {
    All,
    AllExceptWhileTrue,
    None,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum CheckLoopsOption {
    Bool(bool),
    Mode(CheckLoopsMode),
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoConstantConditionConfig {
    pub check_loops: Option<CheckLoopsOption>,
}

// ---------------------------------------------------------------------------
// 25. no-deprecated-html-elements
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoDeprecatedHtmlElementsConfig {
    pub ignores: Vec<String>,
}

// ---------------------------------------------------------------------------
// 26. no-deprecated-router-link-tag-prop
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoDeprecatedRouterLinkTagPropConfig {
    pub components: Vec<String>,
}

// ---------------------------------------------------------------------------
// 27. no-deprecated-slot-attribute
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoDeprecatedSlotAttributeConfig {
    pub ignore: Vec<String>,
    pub ignore_parents: Vec<String>,
}

// ---------------------------------------------------------------------------
// 28. no-duplicate-attr-inheritance
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoDuplicateAttrInheritanceConfig {
    pub check_multi_root_nodes: bool,
}

// ---------------------------------------------------------------------------
// 29. no-duplicate-attributes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoDuplicateAttributesConfig {
    pub allow_coexist_class: bool,
    pub allow_coexist_style: bool,
}

impl Default for NoDuplicateAttributesConfig {
    fn default() -> Self {
        Self { allow_coexist_class: true, allow_coexist_style: true }
    }
}

// ---------------------------------------------------------------------------
// 30. no-empty-pattern
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoEmptyPatternConfig {
    pub allow_object_patterns_as_parameters: bool,
}

// ---------------------------------------------------------------------------
// 31. no-implicit-coercion
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
pub enum ImplicitCoercionOperator {
    #[serde(rename = "~")]
    Tilde,
    #[serde(rename = "!!")]
    DoubleBang,
    #[serde(rename = "+")]
    Plus,
    #[serde(rename = "- -")]
    MinusMinus,
    #[serde(rename = "-")]
    Minus,
    #[serde(rename = "*")]
    Star,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoImplicitCoercionConfig {
    pub boolean: bool,
    pub number: bool,
    pub string: bool,
    pub disallow_template_shorthand: bool,
    pub allow: Vec<ImplicitCoercionOperator>,
}

impl Default for NoImplicitCoercionConfig {
    fn default() -> Self {
        Self {
            boolean: true,
            number: true,
            string: true,
            disallow_template_shorthand: false,
            allow: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// 32. no-irregular-whitespace
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoIrregularWhitespaceConfig {
    pub skip_comments: bool,
    pub skip_strings: bool,
    pub skip_templates: bool,
    pub skip_reg_exps: bool,
    #[serde(rename = "skipHTMLAttributeValues")]
    pub skip_html_attribute_values: bool,
    #[serde(rename = "skipHTMLTextContents")]
    pub skip_html_text_contents: bool,
}

impl Default for NoIrregularWhitespaceConfig {
    fn default() -> Self {
        Self {
            skip_comments: false,
            skip_strings: true,
            skip_templates: false,
            skip_reg_exps: false,
            skip_html_attribute_values: false,
            skip_html_text_contents: false,
        }
    }
}

// ---------------------------------------------------------------------------
// 33. no-literals-in-template
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoLiteralsInTemplateConfig {
    pub ignores: Vec<String>,
}

// ---------------------------------------------------------------------------
// 34. no-lone-template
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoLoneTemplateConfig {
    pub ignore_accessible: bool,
}

// ---------------------------------------------------------------------------
// 35. no-multi-spaces
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoMultiSpacesConfig {
    pub ignore_properties: bool,
    #[serde(rename = "ignoreEOLComments")]
    pub ignore_eol_comments: bool,
}

// ---------------------------------------------------------------------------
// 37. no-mutating-props
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoMutatingPropsConfig {
    pub shallow_only: bool,
}

// ---------------------------------------------------------------------------
// 38. no-parsing-error
// ---------------------------------------------------------------------------

pub type NoParsingErrorConfig = crate::html_errors::NoParsingErrorOptions;

// ---------------------------------------------------------------------------
// 39–47. Variadic restriction rules
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictedBlockObject {
    pub element: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum RestrictedBlockItem {
    Name(String),
    Object(RestrictedBlockObject),
}

variadic_schema_type!(NoRestrictedBlockConfig, RestrictedBlockItem, unique = true);

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictedCallAfterAwaitItem {
    pub module: String,
    pub path: Option<StringOrStringList>,
    pub message: Option<String>,
}

variadic_schema_type!(
    NoRestrictedCallAfterAwaitConfig,
    RestrictedCallAfterAwaitItem,
    unique = true
);

variadic_schema_type!(NoRestrictedClassConfig, String, unique = false);

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictedCustomEventObject {
    pub event: String,
    pub message: Option<String>,
    pub suggest: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum RestrictedCustomEventItem {
    Name(String),
    Object(RestrictedCustomEventObject),
}

variadic_schema_type!(NoRestrictedCustomEventConfig, RestrictedCustomEventItem, unique = true);

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictedHtmlElementObject {
    pub element: StringOrStringList,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum RestrictedHtmlElementItem {
    Name(String),
    Object(RestrictedHtmlElementObject),
}

variadic_schema_type!(NoRestrictedHtmlElementsConfig, RestrictedHtmlElementItem, unique = true);

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum RestrictedStaticAttrValue {
    String(String),
    True(TrueOnly),
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictedStaticAttributeObject {
    pub key: String,
    pub value: Option<RestrictedStaticAttrValue>,
    pub element: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum RestrictedStaticAttributeItem {
    Key(String),
    Object(RestrictedStaticAttributeObject),
}

variadic_schema_type!(
    NoRestrictedStaticAttributeConfig,
    RestrictedStaticAttributeItem,
    unique = true
);

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictedSyntaxObject {
    pub selector: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum RestrictedSyntaxItem {
    Selector(String),
    Object(RestrictedSyntaxObject),
}

variadic_schema_type!(NoRestrictedSyntaxConfig, RestrictedSyntaxItem, unique = true);

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum VBindModifier {
    Prop,
    Camel,
    Sync,
    Attr,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictedVBindObject {
    pub argument: NullableString,
    pub modifiers: Option<Vec<VBindModifier>>,
    pub element: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum RestrictedVBindItem {
    Argument(NullableString),
    Object(RestrictedVBindObject),
}

variadic_schema_type!(NoRestrictedVBindConfig, RestrictedVBindItem, unique = true);

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum VOnModifier {
    Prevent,
    Stop,
    Capture,
    #[serde(rename = "self")]
    Self_,
    Once,
    Passive,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestrictedVOnObject {
    pub argument: NullableString,
    pub element: Option<String>,
    pub message: Option<String>,
    pub modifiers: Option<Vec<VOnModifier>>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum RestrictedVOnItem {
    Argument(NullableString),
    Object(RestrictedVOnObject),
}

variadic_schema_type!(NoRestrictedVOnConfig, RestrictedVOnItem, unique = true);

// ---------------------------------------------------------------------------
// 48–62. Template, undef, unused, and unsupported-feature rules
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoStaticInlineStylesConfig {
    pub allow_binding: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoTemplateShadowConfig {
    pub allow: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoTemplateTargetBlankConfig {
    pub allow_referrer: bool,
    pub enforce_dynamic_links: AlwaysNever,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUndefComponentsConfig {
    pub ignore_patterns: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUndefDirectivesConfig {
    pub ignore: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUndefPropertiesConfig {
    pub ignores: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum UnsupportedVueFeature {
    StyleCssVarsInjection,
    IsAttributeWithVuePrefix,
    VMemo,
    VBindPropModifierShorthand,
    VBindAttrModifier,
    DefineOptions,
    DefineSlots,
    DefineModel,
    VBindSameNameShorthand,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUnsupportedFeaturesConfig {
    pub version: Option<String>,
    pub ignores: Vec<UnsupportedVueFeature>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUnusedComponentsConfig {
    pub ignore_when_binding_present: bool,
}

impl Default for NoUnusedComponentsConfig {
    fn default() -> Self {
        Self { ignore_when_binding_present: true }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum UnusedPropertyGroup {
    Props,
    Data,
    AsyncData,
    Computed,
    Methods,
    Setup,
    Inject,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum UnreferencedPropertyOption {
    UnknownMemberAsUnreferenced,
    ReturnAsUnreferenced,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUnusedPropertiesConfig {
    pub groups: Vec<UnusedPropertyGroup>,
    pub deep_data: bool,
    pub ignore_public_members: bool,
    pub unreferenced_options: Vec<UnreferencedPropertyOption>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUnusedVarsConfig {
    pub ignore_pattern: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUseVIfWithVForConfig {
    pub allow_using_iteration_var: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUselessMustachesConfig {
    pub ignore_includes_comment: bool,
    pub ignore_string_escape: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoUselessVBindConfig {
    pub ignore_includes_comment: bool,
    pub ignore_string_escape: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoVHtmlConfig {
    pub ignore_pattern: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NoVTextVHtmlOnComponentConfig {
    pub allow: Vec<String>,
    pub ignore_element_namespaces: bool,
}

// ---------------------------------------------------------------------------
// 63–82. Remaining expression, component, directive, and valid-* rules
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum ObjectShorthandMode {
    #[default]
    Always,
    Methods,
    Properties,
    Never,
    Consistent,
    ConsistentAsNeeded,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ObjectShorthandOptions {
    pub avoid_quotes: bool,
    pub ignore_constructors: bool,
    pub methods_ignore_pattern: Option<String>,
    pub avoid_explicit_return_arrows: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct ObjectShorthandConfig(ObjectShorthandMode, ObjectShorthandOptions);

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct OrderInComponentsConfig {
    pub order: Vec<StringOrStringList>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct PreferTrueAttributeShorthandOptions {
    pub except: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct PreferTrueAttributeShorthandConfig(AlwaysNever, PreferTrueAttributeShorthandOptions);

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum QuotePropsMode {
    #[default]
    Always,
    AsNeeded,
    Consistent,
    ConsistentAsNeeded,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct QuotePropsOptions {
    pub keywords: bool,
    pub unnecessary: bool,
    pub numbers: bool,
}

impl Default for QuotePropsOptions {
    fn default() -> Self {
        Self { keywords: false, unnecessary: true, numbers: false }
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct QuotePropsConfig(QuotePropsMode, QuotePropsOptions);

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RequireExplicitEmitsConfig {
    pub allow_props: bool,
    pub ignore_mixins: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RequireNamePropertyConfig {
    pub check_script_setup: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RequireToggleInsideTransitionConfig {
    pub additional_directives: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RestrictedComponentNamesConfig {
    pub allow: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
pub enum SlotNameCasingConfig {
    #[default]
    #[serde(rename = "camelCase")]
    CamelCase,
    #[serde(rename = "kebab-case")]
    KebabCase,
    #[serde(rename = "singleword")]
    Singleword,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SortKeysDirection {
    #[default]
    Asc,
    Desc,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct SortKeysOptions {
    pub case_sensitive: bool,
    pub ignore_children_of: Vec<String>,
    pub ignore_grandchildren_of: Vec<String>,
    pub min_keys: u32,
    pub natural: bool,
    pub allow_line_separated_groups: bool,
}

impl Default for SortKeysOptions {
    fn default() -> Self {
        Self {
            case_sensitive: true,
            ignore_children_of: Vec::new(),
            ignore_grandchildren_of: Vec::new(),
            min_keys: 2,
            natural: false,
            allow_line_separated_groups: false,
        }
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct SortKeysConfig(SortKeysDirection, SortKeysOptions);

pub type ThisInTemplateConfig = NeverAlways;

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct VBindStyleOptions {
    pub same_name_shorthand: SameNameShorthandMode,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct VBindStyleConfig(ShorthandLongform, VBindStyleOptions);

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum VForDelimiterStyleConfig {
    #[default]
    In,
    Of,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct VOnEventHyphenationOptions {
    pub autofix: bool,
    pub ignore: Vec<String>,
    pub ignore_tags: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct VOnEventHyphenationConfig(AlwaysNever, VOnEventHyphenationOptions);

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum VOnHandlerStyleSingle {
    Inline,
    InlineFunction,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum VOnHandlerStyleMethodOnly {
    Method,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum VOnHandlerStyleInlineOnly {
    Inline,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum VOnHandlerStyleInlineFunctionOnly {
    InlineFunction,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum VOnHandlerStylePrimary {
    Single(VOnHandlerStyleSingle),
    MethodPair(VOnHandlerStyleMethodOnly, VOnHandlerStyleSingle),
    InlinePair(VOnHandlerStyleInlineOnly, VOnHandlerStyleInlineFunctionOnly),
}

impl Default for VOnHandlerStylePrimary {
    fn default() -> Self {
        Self::MethodPair(VOnHandlerStyleMethodOnly::Method, VOnHandlerStyleSingle::InlineFunction)
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct VOnHandlerStyleOptions {
    pub ignore_includes_comment: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(default)]
pub struct VOnHandlerStyleConfig(VOnHandlerStylePrimary, VOnHandlerStyleOptions);

pub type VOnStyleConfig = ShorthandLongform;

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum VSlotStyleKind {
    #[default]
    Shorthand,
    Longform,
    VSlot,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct VSlotStyleOptions {
    pub at_component: VSlotStyleKind,
    pub default: VSlotStyleKind,
    pub named: ShorthandLongform,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(untagged)]
pub enum VSlotStyleConfig {
    Shorthand(ShorthandLongform),
    Detailed(VSlotStyleOptions),
}

impl Default for VSlotStyleConfig {
    fn default() -> Self {
        Self::Shorthand(ShorthandLongform::Shorthand)
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ValidVForConfig {
    pub allow_empty_alias: bool,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ValidVOnConfig {
    pub modifiers: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[cfg_attr(feature = "ruledocs", derive(JsonSchema))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ValidVSlotConfig {
    pub allow_modifiers: bool,
}
