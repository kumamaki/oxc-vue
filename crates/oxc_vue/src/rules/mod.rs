//! Native `oxc_vue` template & SFC rules.

pub mod attributes_order;
pub mod class_and_directive_rules;
pub mod cross_block_component_and_slot_rules;
pub mod cross_block_emit_rules;
pub mod cross_block_property_rules;
pub mod deprecated_template_rules;
pub mod directive_style_rules;
pub mod html_style_rules;
pub mod multi_word_component_names;
pub mod no_deprecated_html_elements;
pub mod no_dollar_el;
pub mod no_dupe_v_else_if;
pub mod no_parsing_error;
pub mod no_unsupported_features;
pub mod prefer_define_options;
pub mod require_name_property;
pub mod restricted_component_names;
pub mod script_component_rules;
pub mod script_reactivity_and_calls;
pub mod sfc_block_rules;
pub mod static_class_names_order;
pub mod template_essential_rules;
pub mod template_expr_rules;
pub mod template_restriction_rules;
pub mod template_scope_and_handlers;
pub mod v_for_delimiter_style;
pub mod v_for_rules;
pub mod v_if_else_key;
pub mod valid_attribute_name;
pub mod valid_directives;
pub mod valid_template_root;
pub mod valid_v_for;
pub mod valid_v_model;
pub mod valid_v_on;
pub mod valid_v_slot;

use oxc_allocator::Allocator;
use serde_json::Value;

use crate::{
    Finding, HtmlCommentSpan, html_errors::NoParsingErrorOptions, sfc::SfcDocument,
};
use attributes_order::AttributesOrderOptions;
use class_and_directive_rules::{
    ClassAndDirectiveConfig, NoTemplateTargetBlankOptions, NoVHtmlOptions,
    RULE_NO_DUPLICATE_CLASS_NAMES, RULE_NO_MULTIPLE_OBJECTS_IN_CLASS, RULE_NO_ROOT_V_IF,
    RULE_NO_TEMPLATE_TARGET_BLANK, RULE_NO_V_HTML, RULE_NO_V_TEXT,
    RULE_PREFER_SEPARATE_STATIC_CLASS, RULE_USE_V_ON_EXACT,
};
use cross_block_component_and_slot_rules::{
    CrossBlockMiscConfig, NoDuplicateAttrInheritanceOptions, NoUndefComponentsOptions,
    NoUndefDirectivesOptions, NoUnusedComponentsOptions, NoUnusedVarsOptions,
    RULE_NO_DEPRECATED_DOLLAR_LISTENERS_API, RULE_NO_DEPRECATED_DOLLAR_SCOPEDSLOTS_API,
    RULE_NO_DUPLICATE_ATTR_INHERITANCE, RULE_NO_UNDEF_COMPONENTS, RULE_NO_UNDEF_DIRECTIVES,
    RULE_NO_UNUSED_COMPONENTS, RULE_NO_UNUSED_REFS, RULE_NO_UNUSED_VARS,
    RULE_PREFER_USE_TEMPLATE_REF, RULE_REQUIRE_EXPLICIT_SLOTS, RULE_REQUIRE_TYPED_OBJECT_PROP,
};
use cross_block_emit_rules::{
    CrossBlockEmitConfig, CustomEventNameCasingOptions, RULE_CUSTOM_EVENT_NAME_CASING,
    RULE_NO_SHADOW_NATIVE_EVENTS, RULE_NO_UNUSED_EMIT_DECLARATIONS,
    RULE_PREFER_SINGLE_EVENT_PAYLOAD, RULE_REQUIRE_EXPLICIT_EMITS, RequireExplicitEmitsOptions,
};
use cross_block_property_rules::{
    CrossBlockPropertyConfig, NoMutatingPropsOptions, NoUndefPropertiesOptions,
    NoUnusedPropertiesOptions, RULE_NO_MUTATING_PROPS, RULE_NO_UNDEF_PROPERTIES,
    RULE_NO_UNUSED_PROPERTIES, RULE_NO_USE_COMPUTED_LIKE_METHOD,
};
use no_unsupported_features::NoUnsupportedFeaturesOptions;
use deprecated_template_rules::{
    DeprecatedTemplateConfig, NoDeprecatedRouterLinkTagPropOptions,
    NoDeprecatedSlotAttributeOptions, RULE_NO_DEPRECATED_FILTER,
    RULE_NO_DEPRECATED_FUNCTIONAL_TEMPLATE, RULE_NO_DEPRECATED_HTML_ELEMENT_IS,
    RULE_NO_DEPRECATED_INLINE_TEMPLATE, RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP,
    RULE_NO_DEPRECATED_SCOPE_ATTRIBUTE, RULE_NO_DEPRECATED_SLOT_ATTRIBUTE,
    RULE_NO_DEPRECATED_SLOT_SCOPE_ATTRIBUTE, RULE_NO_DEPRECATED_V_BIND_SYNC,
    RULE_NO_DEPRECATED_V_IS, RULE_NO_DEPRECATED_V_ON_NATIVE_MODIFIER,
    RULE_NO_DEPRECATED_V_ON_NUMBER_MODIFIERS,
};
use directive_style_rules::{
    AttributeHyphenationOptions, DirectiveStyleConfig, PreferTrueAttributeShorthandOptions,
    RULE_ATTRIBUTE_HYPHENATION, RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND, RULE_PREFER_V_MODEL,
    RULE_SLOT_NAME_CASING, RULE_THIS_IN_TEMPLATE, RULE_V_BIND_STYLE, RULE_V_ON_EVENT_HYPHENATION,
    RULE_V_ON_STYLE, RULE_V_SLOT_STYLE, SlotNameCasingOption, ThisInTemplateMode,
    VBindStyleOptions, VOnEventHyphenationOptions, VOnStyleOptions, VSlotStyleOptions,
};
use html_style_rules::{
    HtmlButtonHasTypeOptions, HtmlQuotesOptions, HtmlSelfClosingOptions, HtmlStyleConfig,
    MustacheSpacingStyle, NoLiteralsInTemplateOptions, NoMultiSpacesOptions,
    RULE_HTML_BUTTON_HAS_TYPE, RULE_HTML_END_TAGS, RULE_HTML_QUOTES, RULE_HTML_SELF_CLOSING,
    RULE_MUSTACHE_INTERPOLATION_SPACING, RULE_NO_LITERALS_IN_TEMPLATE, RULE_NO_MULTI_SPACES,
    RULE_NO_NEGATED_V_IF_CONDITION, RULE_NO_USELESS_MUSTACHES,
    RULE_NO_USELESS_TEMPLATE_ATTRIBUTES, RULE_NO_USELESS_V_BIND, UselessStringOptions,
};
use multi_word_component_names::MultiWordComponentNamesOptions;
use no_deprecated_html_elements::NoDeprecatedHtmlElementsOptions;
use require_name_property::RequireNamePropertyOptions;
use restricted_component_names::RestrictedComponentNamesOptions;
use script_component_rules::{
    ComponentApiStyleOptions, DefineMacrosOrderOptions, MatchComponentFileNameOptions,
    OrderInComponentsOptions, RULE_COMPONENT_API_STYLE, RULE_DEFINE_MACROS_ORDER,
    RULE_JSX_USES_VARS, RULE_MATCH_COMPONENT_FILE_NAME, RULE_ORDER_IN_COMPONENTS,
    RULE_REQUIRE_EXPOSE, RULE_SORT_KEYS, ScriptComponentConfig, SortKeysOptions,
};
use script_reactivity_and_calls::{
    NoRestrictedCallAfterAwaitOptions, NoRestrictedCustomEventOptions, RULE_NO_REF_AS_OPERAND,
    RULE_NO_REF_OBJECT_REACTIVITY_LOSS, RULE_NO_RESTRICTED_CALL_AFTER_AWAIT,
    RULE_NO_RESTRICTED_CUSTOM_EVENT, RULE_NO_SETUP_PROPS_REACTIVITY_LOSS, ScriptReactivityConfig,
};
use sfc_block_rules::{
    BlockLangOptions, BlockOrderOptions, EnforceStyleAttributeOptions, MaxLinesPerBlockOptions,
    MaxTemplateDepthOptions, NoRestrictedBlockOptions, RULE_BLOCK_LANG, RULE_BLOCK_ORDER,
    RULE_ENFORCE_STYLE_ATTRIBUTE, RULE_MAX_LINES_PER_BLOCK, RULE_MAX_TEMPLATE_DEPTH,
    RULE_NO_CONTENT_OUTSIDE_BLOCK, RULE_NO_EMPTY_COMPONENT_BLOCK, RULE_NO_RESTRICTED_BLOCK,
    SfcBlockConfig,
};
use template_essential_rules::{
    NoChildContentOptions, NoDuplicateAttributesOptions, NoLoneTemplateOptions,
    NoVTextVHtmlOnComponentOptions, RULE_NO_CHILD_CONTENT, RULE_NO_DUPLICATE_ATTRIBUTES,
    RULE_NO_LONE_TEMPLATE, RULE_NO_TEMPLATE_KEY, RULE_NO_TEXTAREA_MUSTACHE,
    RULE_NO_V_TEXT_V_HTML_ON_COMPONENT, RULE_REQUIRE_COMPONENT_IS,
    RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION, RequireToggleInsideTransitionOptions,
    TemplateEssentialConfig,
};
use template_expr_rules::{
    CamelcaseOptions, DotNotationOptions, EqeqeqOptions, NoConsoleOptions,
    NoConstantConditionOptions, NoEmptyPatternOptions, NoImplicitCoercionOptions,
    NoRestrictedSyntaxOptions, ObjectShorthandOptions, QuotePropsOptions, RULE_CAMELCASE,
    RULE_DOT_NOTATION, RULE_EQEQEQ, RULE_NO_CONSOLE, RULE_NO_CONSTANT_CONDITION,
    RULE_NO_EMPTY_PATTERN, RULE_NO_IMPLICIT_COERCION, RULE_NO_LOSS_OF_PRECISION,
    RULE_NO_NEGATED_CONDITION, RULE_NO_RESTRICTED_SYNTAX, RULE_NO_SPARSE_ARRAYS,
    RULE_NO_USELESS_CONCAT, RULE_OBJECT_SHORTHAND, RULE_PREFER_TEMPLATE, RULE_QUOTE_PROPS,
    TemplateExprConfig,
};
use template_restriction_rules::{
    ComponentNameInTemplateCasingOptions, NoBareStringsOptions, NoIrregularWhitespaceOptions,
    NoRestrictedClassOptions, NoRestrictedHtmlElementsOptions, NoRestrictedStaticAttributeOptions,
    NoRestrictedVBindOptions, NoRestrictedVOnOptions, NoStaticInlineStylesOptions,
    RULE_COMPONENT_NAME_IN_TEMPLATE_CASING, RULE_NO_BARE_STRINGS_IN_TEMPLATE,
    RULE_NO_IRREGULAR_WHITESPACE, RULE_NO_RESTRICTED_CLASS, RULE_NO_RESTRICTED_HTML_ELEMENTS,
    RULE_NO_RESTRICTED_STATIC_ATTRIBUTE, RULE_NO_RESTRICTED_V_BIND, RULE_NO_RESTRICTED_V_ON,
    RULE_NO_STATIC_INLINE_STYLES, TemplateRestrictionConfig,
};
use template_scope_and_handlers::{
    NoTemplateShadowOptions, RULE_NO_TEMPLATE_SHADOW, RULE_V_ON_HANDLER_STYLE,
    VOnHandlerStyleOptions,
};
use v_for_delimiter_style::VForDelimiterStyle;
use v_for_rules::{
    NoUseVIfWithVForOptions, RULE_NO_USE_V_ELSE_WITH_V_FOR, RULE_NO_USE_V_IF_WITH_V_FOR,
    RULE_NO_V_FOR_TEMPLATE_KEY_ON_CHILD, RULE_REQUIRE_V_FOR_KEY, VForRuleConfig,
};
use valid_directives::{
    RULE_VALID_V_BIND, RULE_VALID_V_CLOAK, RULE_VALID_V_ELSE, RULE_VALID_V_ELSE_IF,
    RULE_VALID_V_HTML, RULE_VALID_V_IF, RULE_VALID_V_IS, RULE_VALID_V_MEMO, RULE_VALID_V_ONCE,
    RULE_VALID_V_PRE, RULE_VALID_V_SHOW, RULE_VALID_V_TEXT, ValidDirectiveFlags,
};
use valid_v_for::ValidVForOptions;
use valid_v_on::ValidVOnOptions;
use valid_v_slot::ValidVSlotOptions;

/// Returns `true` when `rule` is implemented natively in `oxc_vue`.
pub fn is_native_rule(rule: &str) -> bool {
    matches!(
        rule,
        no_deprecated_html_elements::RULE_NAME
            | no_dollar_el::RULE_NAME
            | no_dupe_v_else_if::RULE_NAME
            | no_parsing_error::RULE_NAME
            | prefer_define_options::RULE_NAME
            | require_name_property::RULE_NAME
            | restricted_component_names::RULE_NAME
            | static_class_names_order::RULE_NAME
            | v_for_delimiter_style::RULE_NAME
            | v_if_else_key::RULE_NAME
            | valid_attribute_name::RULE_NAME
            | valid_template_root::RULE_NAME
            | valid_v_for::RULE_NAME
            | valid_v_model::RULE_NAME
            | valid_v_on::RULE_NAME
            | valid_v_slot::RULE_NAME
            | RULE_VALID_V_CLOAK
            | RULE_VALID_V_ONCE
            | RULE_VALID_V_PRE
            | RULE_VALID_V_HTML
            | RULE_VALID_V_TEXT
            | RULE_VALID_V_SHOW
            | RULE_VALID_V_IF
            | RULE_VALID_V_ELSE_IF
            | RULE_VALID_V_ELSE
            | RULE_VALID_V_IS
            | RULE_VALID_V_MEMO
            | RULE_VALID_V_BIND
            | RULE_REQUIRE_V_FOR_KEY
            | RULE_NO_USE_V_IF_WITH_V_FOR
            | RULE_NO_USE_V_ELSE_WITH_V_FOR
            | RULE_NO_V_FOR_TEMPLATE_KEY_ON_CHILD
            | RULE_NO_DUPLICATE_ATTRIBUTES
            | RULE_NO_LONE_TEMPLATE
            | RULE_NO_TEMPLATE_KEY
            | RULE_NO_TEXTAREA_MUSTACHE
            | RULE_NO_V_TEXT_V_HTML_ON_COMPONENT
            | RULE_NO_CHILD_CONTENT
            | RULE_REQUIRE_COMPONENT_IS
            | RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION
            | RULE_NO_DEPRECATED_FILTER
            | RULE_NO_DEPRECATED_FUNCTIONAL_TEMPLATE
            | RULE_NO_DEPRECATED_HTML_ELEMENT_IS
            | RULE_NO_DEPRECATED_INLINE_TEMPLATE
            | RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP
            | RULE_NO_DEPRECATED_SCOPE_ATTRIBUTE
            | RULE_NO_DEPRECATED_SLOT_ATTRIBUTE
            | RULE_NO_DEPRECATED_SLOT_SCOPE_ATTRIBUTE
            | RULE_NO_DEPRECATED_V_BIND_SYNC
            | RULE_NO_DEPRECATED_V_IS
            | RULE_NO_DEPRECATED_V_ON_NATIVE_MODIFIER
            | RULE_NO_DEPRECATED_V_ON_NUMBER_MODIFIERS
            | RULE_NO_V_HTML
            | RULE_NO_V_TEXT
            | RULE_NO_TEMPLATE_TARGET_BLANK
            | RULE_NO_MULTIPLE_OBJECTS_IN_CLASS
            | RULE_NO_DUPLICATE_CLASS_NAMES
            | RULE_PREFER_SEPARATE_STATIC_CLASS
            | RULE_NO_ROOT_V_IF
            | RULE_USE_V_ON_EXACT
            | RULE_BLOCK_LANG
            | RULE_BLOCK_ORDER
            | RULE_ENFORCE_STYLE_ATTRIBUTE
            | RULE_MAX_LINES_PER_BLOCK
            | RULE_MAX_TEMPLATE_DEPTH
            | RULE_NO_CONTENT_OUTSIDE_BLOCK
            | RULE_NO_EMPTY_COMPONENT_BLOCK
            | RULE_NO_RESTRICTED_BLOCK
            | multi_word_component_names::RULE_NAME
            | RULE_HTML_BUTTON_HAS_TYPE
            | RULE_HTML_END_TAGS
            | RULE_HTML_QUOTES
            | RULE_HTML_SELF_CLOSING
            | RULE_NO_NEGATED_V_IF_CONDITION
            | RULE_NO_USELESS_MUSTACHES
            | RULE_NO_USELESS_TEMPLATE_ATTRIBUTES
            | RULE_NO_USELESS_V_BIND
            | RULE_NO_LITERALS_IN_TEMPLATE
            | RULE_NO_MULTI_SPACES
            | RULE_MUSTACHE_INTERPOLATION_SPACING
            | RULE_ATTRIBUTE_HYPHENATION
            | RULE_V_BIND_STYLE
            | RULE_V_ON_STYLE
            | RULE_V_SLOT_STYLE
            | RULE_V_ON_EVENT_HYPHENATION
            | RULE_SLOT_NAME_CASING
            | RULE_THIS_IN_TEMPLATE
            | RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND
            | RULE_PREFER_V_MODEL
            | RULE_NO_RESTRICTED_CLASS
            | RULE_NO_RESTRICTED_HTML_ELEMENTS
            | RULE_NO_RESTRICTED_STATIC_ATTRIBUTE
            | RULE_NO_RESTRICTED_V_BIND
            | RULE_NO_RESTRICTED_V_ON
            | RULE_NO_STATIC_INLINE_STYLES
            | RULE_NO_BARE_STRINGS_IN_TEMPLATE
            | RULE_NO_IRREGULAR_WHITESPACE
            | RULE_COMPONENT_NAME_IN_TEMPLATE_CASING
            | attributes_order::RULE_NAME
            | RULE_NO_TEMPLATE_SHADOW
            | RULE_V_ON_HANDLER_STYLE
            | RULE_CAMELCASE
            | RULE_DOT_NOTATION
            | RULE_EQEQEQ
            | RULE_NO_CONSOLE
            | RULE_NO_CONSTANT_CONDITION
            | RULE_NO_EMPTY_PATTERN
            | RULE_NO_IMPLICIT_COERCION
            | RULE_NO_LOSS_OF_PRECISION
            | RULE_NO_NEGATED_CONDITION
            | RULE_NO_RESTRICTED_SYNTAX
            | RULE_NO_SPARSE_ARRAYS
            | RULE_NO_USELESS_CONCAT
            | RULE_OBJECT_SHORTHAND
            | RULE_PREFER_TEMPLATE
            | RULE_QUOTE_PROPS
            | RULE_COMPONENT_API_STYLE
            | RULE_DEFINE_MACROS_ORDER
            | RULE_ORDER_IN_COMPONENTS
            | RULE_MATCH_COMPONENT_FILE_NAME
            | RULE_REQUIRE_EXPOSE
            | RULE_SORT_KEYS
            | RULE_JSX_USES_VARS
            | RULE_NO_REF_AS_OPERAND
            | RULE_NO_REF_OBJECT_REACTIVITY_LOSS
            | RULE_NO_RESTRICTED_CALL_AFTER_AWAIT
            | RULE_NO_RESTRICTED_CUSTOM_EVENT
            | RULE_NO_SETUP_PROPS_REACTIVITY_LOSS
            | RULE_CUSTOM_EVENT_NAME_CASING
            | RULE_NO_SHADOW_NATIVE_EVENTS
            | RULE_NO_UNUSED_EMIT_DECLARATIONS
            | RULE_PREFER_SINGLE_EVENT_PAYLOAD
            | RULE_REQUIRE_EXPLICIT_EMITS
            | RULE_NO_DEPRECATED_DOLLAR_LISTENERS_API
            | RULE_NO_DEPRECATED_DOLLAR_SCOPEDSLOTS_API
            | RULE_NO_DUPLICATE_ATTR_INHERITANCE
            | RULE_NO_UNDEF_COMPONENTS
            | RULE_NO_UNDEF_DIRECTIVES
            | RULE_NO_UNUSED_COMPONENTS
            | RULE_NO_UNUSED_VARS
            | RULE_REQUIRE_EXPLICIT_SLOTS
            | RULE_REQUIRE_TYPED_OBJECT_PROP
            | RULE_PREFER_USE_TEMPLATE_REF
            | RULE_NO_UNUSED_REFS
            | RULE_NO_MUTATING_PROPS
            | RULE_NO_UNDEF_PROPERTIES
            | RULE_NO_UNUSED_PROPERTIES
            | RULE_NO_USE_COMPUTED_LIKE_METHOD
            | no_unsupported_features::RULE_NAME
    )
}

/// Returns `true` when a native `oxc_vue` rule accepts configuration options.
pub fn supports_native_options(rule: &str) -> bool {
    matches!(
        rule,
        no_deprecated_html_elements::RULE_NAME
            | no_parsing_error::RULE_NAME
            | require_name_property::RULE_NAME
            | restricted_component_names::RULE_NAME
            | v_for_delimiter_style::RULE_NAME
            | valid_v_for::RULE_NAME
            | valid_v_on::RULE_NAME
            | valid_v_slot::RULE_NAME
            | RULE_NO_USE_V_IF_WITH_V_FOR
            | RULE_NO_DUPLICATE_ATTRIBUTES
            | RULE_NO_LONE_TEMPLATE
            | RULE_NO_V_TEXT_V_HTML_ON_COMPONENT
            | RULE_NO_CHILD_CONTENT
            | RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION
            | RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP
            | RULE_NO_DEPRECATED_SLOT_ATTRIBUTE
            | RULE_NO_V_HTML
            | RULE_NO_TEMPLATE_TARGET_BLANK
            | RULE_BLOCK_LANG
            | RULE_BLOCK_ORDER
            | RULE_ENFORCE_STYLE_ATTRIBUTE
            | RULE_MAX_LINES_PER_BLOCK
            | RULE_MAX_TEMPLATE_DEPTH
            | RULE_NO_RESTRICTED_BLOCK
            | multi_word_component_names::RULE_NAME
            | RULE_HTML_BUTTON_HAS_TYPE
            | RULE_HTML_QUOTES
            | RULE_HTML_SELF_CLOSING
            | RULE_NO_USELESS_MUSTACHES
            | RULE_NO_USELESS_V_BIND
            | RULE_NO_LITERALS_IN_TEMPLATE
            | RULE_NO_MULTI_SPACES
            | RULE_MUSTACHE_INTERPOLATION_SPACING
            | RULE_ATTRIBUTE_HYPHENATION
            | RULE_V_BIND_STYLE
            | RULE_V_ON_STYLE
            | RULE_V_SLOT_STYLE
            | RULE_V_ON_EVENT_HYPHENATION
            | RULE_SLOT_NAME_CASING
            | RULE_THIS_IN_TEMPLATE
            | RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND
            | RULE_NO_RESTRICTED_CLASS
            | RULE_NO_RESTRICTED_HTML_ELEMENTS
            | RULE_NO_RESTRICTED_STATIC_ATTRIBUTE
            | RULE_NO_RESTRICTED_V_BIND
            | RULE_NO_RESTRICTED_V_ON
            | RULE_NO_STATIC_INLINE_STYLES
            | RULE_NO_BARE_STRINGS_IN_TEMPLATE
            | RULE_NO_IRREGULAR_WHITESPACE
            | RULE_COMPONENT_NAME_IN_TEMPLATE_CASING
            | attributes_order::RULE_NAME
            | RULE_NO_TEMPLATE_SHADOW
            | RULE_V_ON_HANDLER_STYLE
            | RULE_CAMELCASE
            | RULE_DOT_NOTATION
            | RULE_EQEQEQ
            | RULE_NO_CONSOLE
            | RULE_NO_CONSTANT_CONDITION
            | RULE_NO_EMPTY_PATTERN
            | RULE_NO_IMPLICIT_COERCION
            | RULE_NO_RESTRICTED_SYNTAX
            | RULE_OBJECT_SHORTHAND
            | RULE_QUOTE_PROPS
            | RULE_COMPONENT_API_STYLE
            | RULE_DEFINE_MACROS_ORDER
            | RULE_ORDER_IN_COMPONENTS
            | RULE_MATCH_COMPONENT_FILE_NAME
            | RULE_SORT_KEYS
            | RULE_NO_RESTRICTED_CALL_AFTER_AWAIT
            | RULE_NO_RESTRICTED_CUSTOM_EVENT
            | RULE_CUSTOM_EVENT_NAME_CASING
            | RULE_REQUIRE_EXPLICIT_EMITS
            | RULE_NO_DUPLICATE_ATTR_INHERITANCE
            | RULE_NO_UNDEF_COMPONENTS
            | RULE_NO_UNDEF_DIRECTIVES
            | RULE_NO_UNUSED_COMPONENTS
            | RULE_NO_UNUSED_VARS
            | RULE_NO_MUTATING_PROPS
            | RULE_NO_UNDEF_PROPERTIES
            | RULE_NO_UNUSED_PROPERTIES
            | no_unsupported_features::RULE_NAME
    )
}

/// Validate a native `oxc_vue` rule's ESLint options array.
///
/// # Errors
///
/// Returns an error string when the rule rejects options or deserialization fails.
pub fn validate_native_options(rule: &str, raw: &[Value]) -> Result<(), String> {
    if raw.is_empty() {
        return Ok(());
    }
    match rule {
        no_deprecated_html_elements::RULE_NAME => {
            NoDeprecatedHtmlElementsOptions::from_raw(raw).map(|_| ())
        }
        no_parsing_error::RULE_NAME => parse_no_parsing_error_options(raw).map(|_| ()),
        require_name_property::RULE_NAME => RequireNamePropertyOptions::from_raw(raw).map(|_| ()),
        restricted_component_names::RULE_NAME => {
            RestrictedComponentNamesOptions::from_raw(raw).map(|_| ())
        }
        v_for_delimiter_style::RULE_NAME => parse_v_for_delimiter_style_options(raw).map(|_| ()),
        valid_v_for::RULE_NAME => ValidVForOptions::from_raw(raw).map(|_| ()),
        valid_v_on::RULE_NAME => ValidVOnOptions::from_raw(raw).map(|_| ()),
        valid_v_slot::RULE_NAME => ValidVSlotOptions::from_raw(raw).map(|_| ()),
        RULE_NO_USE_V_IF_WITH_V_FOR => NoUseVIfWithVForOptions::from_raw(raw).map(|_| ()),
        RULE_NO_DUPLICATE_ATTRIBUTES => NoDuplicateAttributesOptions::from_raw(raw).map(|_| ()),
        RULE_NO_LONE_TEMPLATE => NoLoneTemplateOptions::from_raw(raw).map(|_| ()),
        RULE_NO_V_TEXT_V_HTML_ON_COMPONENT => {
            NoVTextVHtmlOnComponentOptions::from_raw(raw).map(|_| ())
        }
        RULE_NO_CHILD_CONTENT => NoChildContentOptions::from_raw(raw).map(|_| ()),
        RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION => {
            RequireToggleInsideTransitionOptions::from_raw(raw).map(|_| ())
        }
        RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP => {
            NoDeprecatedRouterLinkTagPropOptions::from_raw(raw).map(|_| ())
        }
        RULE_NO_DEPRECATED_SLOT_ATTRIBUTE => {
            NoDeprecatedSlotAttributeOptions::from_raw(raw).map(|_| ())
        }
        RULE_NO_V_HTML => NoVHtmlOptions::from_raw(raw).map(|_| ()),
        RULE_NO_TEMPLATE_TARGET_BLANK => NoTemplateTargetBlankOptions::from_raw(raw).map(|_| ()),
        RULE_BLOCK_LANG => BlockLangOptions::from_raw(raw).map(|_| ()),
        RULE_BLOCK_ORDER => BlockOrderOptions::from_raw(raw).map(|_| ()),
        RULE_ENFORCE_STYLE_ATTRIBUTE => EnforceStyleAttributeOptions::from_raw(raw).map(|_| ()),
        RULE_MAX_LINES_PER_BLOCK => MaxLinesPerBlockOptions::from_raw(raw).map(|_| ()),
        RULE_MAX_TEMPLATE_DEPTH => MaxTemplateDepthOptions::from_raw(raw).map(|_| ()),
        RULE_NO_RESTRICTED_BLOCK => NoRestrictedBlockOptions::from_raw(raw).map(|_| ()),
        multi_word_component_names::RULE_NAME => {
            MultiWordComponentNamesOptions::from_raw(raw).map(|_| ())
        }
        RULE_HTML_BUTTON_HAS_TYPE => HtmlButtonHasTypeOptions::from_raw(raw).map(|_| ()),
        RULE_HTML_QUOTES => HtmlQuotesOptions::from_raw(raw).map(|_| ()),
        RULE_HTML_SELF_CLOSING => HtmlSelfClosingOptions::from_raw(raw).map(|_| ()),
        RULE_NO_USELESS_MUSTACHES | RULE_NO_USELESS_V_BIND => {
            UselessStringOptions::from_raw(raw).map(|_| ())
        }
        RULE_NO_LITERALS_IN_TEMPLATE => NoLiteralsInTemplateOptions::from_raw(raw).map(|_| ()),
        RULE_NO_MULTI_SPACES => NoMultiSpacesOptions::from_raw(raw).map(|_| ()),
        RULE_MUSTACHE_INTERPOLATION_SPACING => MustacheSpacingStyle::from_raw(raw).map(|_| ()),
        RULE_ATTRIBUTE_HYPHENATION => AttributeHyphenationOptions::from_raw(raw).map(|_| ()),
        RULE_V_BIND_STYLE => VBindStyleOptions::from_raw(raw).map(|_| ()),
        RULE_V_ON_STYLE => VOnStyleOptions::from_raw(raw).map(|_| ()),
        RULE_V_SLOT_STYLE => VSlotStyleOptions::from_raw(raw).map(|_| ()),
        RULE_V_ON_EVENT_HYPHENATION => VOnEventHyphenationOptions::from_raw(raw).map(|_| ()),
        RULE_SLOT_NAME_CASING => SlotNameCasingOption::from_raw(raw).map(|_| ()),
        RULE_THIS_IN_TEMPLATE => ThisInTemplateMode::from_raw(raw).map(|_| ()),
        RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND => {
            PreferTrueAttributeShorthandOptions::from_raw(raw).map(|_| ())
        }
        RULE_NO_RESTRICTED_CLASS => NoRestrictedClassOptions::from_raw(raw).map(|_| ()),
        RULE_NO_RESTRICTED_HTML_ELEMENTS => {
            NoRestrictedHtmlElementsOptions::from_raw(raw).map(|_| ())
        }
        RULE_NO_RESTRICTED_STATIC_ATTRIBUTE => {
            NoRestrictedStaticAttributeOptions::from_raw(raw).map(|_| ())
        }
        RULE_NO_RESTRICTED_V_BIND => NoRestrictedVBindOptions::from_raw(raw).map(|_| ()),
        RULE_NO_RESTRICTED_V_ON => NoRestrictedVOnOptions::from_raw(raw).map(|_| ()),
        RULE_NO_STATIC_INLINE_STYLES => NoStaticInlineStylesOptions::from_raw(raw).map(|_| ()),
        RULE_NO_BARE_STRINGS_IN_TEMPLATE => NoBareStringsOptions::from_raw(raw).map(|_| ()),
        RULE_NO_IRREGULAR_WHITESPACE => NoIrregularWhitespaceOptions::from_raw(raw).map(|_| ()),
        RULE_COMPONENT_NAME_IN_TEMPLATE_CASING => {
            ComponentNameInTemplateCasingOptions::from_raw(raw).map(|_| ())
        }
        attributes_order::RULE_NAME => AttributesOrderOptions::from_raw(raw).map(|_| ()),
        RULE_NO_TEMPLATE_SHADOW => NoTemplateShadowOptions::from_raw(raw).map(|_| ()),
        RULE_V_ON_HANDLER_STYLE => VOnHandlerStyleOptions::from_raw(raw).map(|_| ()),
        RULE_CAMELCASE => CamelcaseOptions::from_raw(raw).map(|_| ()),
        RULE_DOT_NOTATION => DotNotationOptions::from_raw(raw).map(|_| ()),
        RULE_EQEQEQ => EqeqeqOptions::from_raw(raw).map(|_| ()),
        RULE_NO_CONSOLE => NoConsoleOptions::from_raw(raw).map(|_| ()),
        RULE_NO_CONSTANT_CONDITION => NoConstantConditionOptions::from_raw(raw).map(|_| ()),
        RULE_NO_EMPTY_PATTERN => NoEmptyPatternOptions::from_raw(raw).map(|_| ()),
        RULE_NO_IMPLICIT_COERCION => NoImplicitCoercionOptions::from_raw(raw).map(|_| ()),
        RULE_NO_RESTRICTED_SYNTAX => NoRestrictedSyntaxOptions::from_raw(raw).map(|_| ()),
        RULE_OBJECT_SHORTHAND => ObjectShorthandOptions::from_raw(raw).map(|_| ()),
        RULE_QUOTE_PROPS => QuotePropsOptions::from_raw(raw).map(|_| ()),
        RULE_COMPONENT_API_STYLE => ComponentApiStyleOptions::from_eslint(raw).map(|_| ()),
        RULE_DEFINE_MACROS_ORDER => DefineMacrosOrderOptions::from_eslint(raw).map(|_| ()),
        RULE_ORDER_IN_COMPONENTS => OrderInComponentsOptions::from_eslint(raw).map(|_| ()),
        RULE_MATCH_COMPONENT_FILE_NAME => {
            MatchComponentFileNameOptions::from_eslint(raw).map(|_| ())
        }
        RULE_SORT_KEYS => SortKeysOptions::from_eslint(raw).map(|_| ()),
        RULE_NO_RESTRICTED_CALL_AFTER_AWAIT => {
            NoRestrictedCallAfterAwaitOptions::from_eslint(raw).map(|_| ())
        }
        RULE_NO_RESTRICTED_CUSTOM_EVENT => {
            NoRestrictedCustomEventOptions::from_eslint(raw).map(|_| ())
        }
        RULE_CUSTOM_EVENT_NAME_CASING => CustomEventNameCasingOptions::from_eslint(raw).map(|_| ()),
        RULE_REQUIRE_EXPLICIT_EMITS => RequireExplicitEmitsOptions::from_eslint(raw).map(|_| ()),
        RULE_NO_DUPLICATE_ATTR_INHERITANCE => {
            NoDuplicateAttrInheritanceOptions::from_eslint(raw).map(|_| ())
        }
        RULE_NO_UNDEF_COMPONENTS => NoUndefComponentsOptions::from_eslint(raw).map(|_| ()),
        RULE_NO_UNDEF_DIRECTIVES => NoUndefDirectivesOptions::from_eslint(raw).map(|_| ()),
        RULE_NO_UNUSED_COMPONENTS => NoUnusedComponentsOptions::from_eslint(raw).map(|_| ()),
        RULE_NO_UNUSED_VARS => NoUnusedVarsOptions::from_eslint(raw).map(|_| ()),
        RULE_NO_MUTATING_PROPS => NoMutatingPropsOptions::from_eslint(raw).map(|_| ()),
        RULE_NO_UNDEF_PROPERTIES => NoUndefPropertiesOptions::from_eslint(raw).map(|_| ()),
        RULE_NO_UNUSED_PROPERTIES => NoUnusedPropertiesOptions::from_eslint(raw).map(|_| ()),
        no_unsupported_features::RULE_NAME => {
            NoUnsupportedFeaturesOptions::from_eslint(raw).map(|_| ())
        }
        _ => Err("This rule does not accept configuration options.".to_string()),
    }
}

/// Configured native rules to execute on each `.vue` SFC (and applicable JS/TS modules).
#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "one enable bit per native rule without options")]
pub struct NativeRuleSet {
    pub attributes_order: Option<AttributesOrderOptions>,
    pub class_and_directive: ClassAndDirectiveConfig,
    pub cross_block_emit: CrossBlockEmitConfig,
    pub cross_block_misc: CrossBlockMiscConfig,
    pub cross_block_property: CrossBlockPropertyConfig,
    pub deprecated_template: DeprecatedTemplateConfig,
    pub directive_style: DirectiveStyleConfig,
    pub html_style: HtmlStyleConfig,
    pub multi_word_component_names: Option<MultiWordComponentNamesOptions>,
    pub no_deprecated_html_elements: Option<NoDeprecatedHtmlElementsOptions>,
    pub no_dollar_el: bool,
    pub no_dupe_v_else_if: bool,
    pub no_parsing_error: Option<NoParsingErrorOptions>,
    pub no_template_shadow: Option<NoTemplateShadowOptions>,
    pub no_unsupported_features: Option<NoUnsupportedFeaturesOptions>,
    pub prefer_define_options: bool,
    pub require_name_property: Option<RequireNamePropertyOptions>,
    pub restricted_component_names: Option<RestrictedComponentNamesOptions>,
    pub script_component: ScriptComponentConfig,
    pub script_reactivity: ScriptReactivityConfig,
    pub sfc_block: SfcBlockConfig,
    pub static_class_names_order: bool,
    pub template_essential: TemplateEssentialConfig,
    pub template_expr: TemplateExprConfig,
    pub template_restriction: TemplateRestrictionConfig,
    pub v_on_handler_style: Option<VOnHandlerStyleOptions>,
    pub v_for_delimiter_style: Option<VForDelimiterStyle>,
    pub v_for_rules: VForRuleConfig,
    pub v_if_else_key: bool,
    pub valid_attribute_name: bool,
    pub valid_directives: ValidDirectiveFlags,
    pub valid_template_root: bool,
    pub valid_v_for: Option<ValidVForOptions>,
    pub valid_v_model: bool,
    pub valid_v_on: Option<ValidVOnOptions>,
    pub valid_v_slot: Option<ValidVSlotOptions>,
}

impl NativeRuleSet {
    /// Build a configured native rule set from enabled rule names and their ESLint options.
    ///
    /// # Errors
    ///
    /// Returns an error string if any enabled native rule's options fail schema validation.
    pub fn build(rules: &[String], rule_options: &[(String, Vec<Value>)]) -> Result<Self, String> {
        let mut set = Self::default();
        for rule in rules {
            match rule.as_str() {
                no_deprecated_html_elements::RULE_NAME => {
                    let opts = find_options(rule_options, no_deprecated_html_elements::RULE_NAME)
                        .map(NoDeprecatedHtmlElementsOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.no_deprecated_html_elements = Some(opts);
                }
                no_dollar_el::RULE_NAME => set.no_dollar_el = true,
                no_dupe_v_else_if::RULE_NAME => set.no_dupe_v_else_if = true,
                no_parsing_error::RULE_NAME => {
                    let opts = find_options(rule_options, no_parsing_error::RULE_NAME)
                        .map(parse_no_parsing_error_options)
                        .transpose()?
                        .unwrap_or_default();
                    set.no_parsing_error = Some(opts);
                }
                prefer_define_options::RULE_NAME => set.prefer_define_options = true,
                require_name_property::RULE_NAME => {
                    let opts = find_options(rule_options, require_name_property::RULE_NAME)
                        .map(RequireNamePropertyOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.require_name_property = Some(opts);
                }
                restricted_component_names::RULE_NAME => {
                    let opts = find_options(rule_options, restricted_component_names::RULE_NAME)
                        .map(RestrictedComponentNamesOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.restricted_component_names = Some(opts);
                }
                static_class_names_order::RULE_NAME => set.static_class_names_order = true,
                v_for_delimiter_style::RULE_NAME => {
                    let opts = find_options(rule_options, v_for_delimiter_style::RULE_NAME)
                        .map(parse_v_for_delimiter_style_options)
                        .transpose()?
                        .unwrap_or_default();
                    set.v_for_delimiter_style = Some(opts);
                }
                v_if_else_key::RULE_NAME => set.v_if_else_key = true,
                valid_attribute_name::RULE_NAME => set.valid_attribute_name = true,
                valid_template_root::RULE_NAME => set.valid_template_root = true,
                valid_v_for::RULE_NAME => {
                    let opts = find_options(rule_options, valid_v_for::RULE_NAME)
                        .map(ValidVForOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.valid_v_for = Some(opts);
                }
                valid_v_model::RULE_NAME => set.valid_v_model = true,
                valid_v_on::RULE_NAME => {
                    let opts = find_options(rule_options, valid_v_on::RULE_NAME)
                        .map(ValidVOnOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.valid_v_on = Some(opts);
                }
                valid_v_slot::RULE_NAME => {
                    let opts = find_options(rule_options, valid_v_slot::RULE_NAME)
                        .map(ValidVSlotOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.valid_v_slot = Some(opts);
                }
                RULE_REQUIRE_V_FOR_KEY => set.v_for_rules.require_v_for_key = true,
                RULE_NO_USE_V_IF_WITH_V_FOR => {
                    let opts = find_options(rule_options, RULE_NO_USE_V_IF_WITH_V_FOR)
                        .map(NoUseVIfWithVForOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.v_for_rules.no_use_v_if_with_v_for = Some(opts);
                }
                RULE_NO_USE_V_ELSE_WITH_V_FOR => set.v_for_rules.no_use_v_else_with_v_for = true,
                RULE_NO_V_FOR_TEMPLATE_KEY_ON_CHILD => {
                    set.v_for_rules.no_v_for_template_key_on_child = true;
                }
                RULE_NO_DUPLICATE_ATTRIBUTES => {
                    let opts = find_options(rule_options, RULE_NO_DUPLICATE_ATTRIBUTES)
                        .map(NoDuplicateAttributesOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_essential.no_duplicate_attributes = Some(opts);
                }
                RULE_NO_LONE_TEMPLATE => {
                    let opts = find_options(rule_options, RULE_NO_LONE_TEMPLATE)
                        .map(NoLoneTemplateOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_essential.no_lone_template = Some(opts);
                }
                RULE_NO_TEMPLATE_KEY => set.template_essential.no_template_key = true,
                RULE_NO_TEXTAREA_MUSTACHE => set.template_essential.no_textarea_mustache = true,
                RULE_NO_V_TEXT_V_HTML_ON_COMPONENT => {
                    let opts = find_options(rule_options, RULE_NO_V_TEXT_V_HTML_ON_COMPONENT)
                        .map(NoVTextVHtmlOnComponentOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_essential.no_v_text_v_html_on_component = Some(opts);
                }
                RULE_NO_CHILD_CONTENT => {
                    let opts = find_options(rule_options, RULE_NO_CHILD_CONTENT)
                        .map(NoChildContentOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_essential.no_child_content = Some(opts);
                }
                RULE_REQUIRE_COMPONENT_IS => set.template_essential.require_component_is = true,
                RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION => {
                    let opts = find_options(rule_options, RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION)
                        .map(RequireToggleInsideTransitionOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_essential.require_toggle_inside_transition = Some(opts);
                }
                RULE_NO_DEPRECATED_FILTER => set.deprecated_template.no_deprecated_filter = true,
                RULE_NO_DEPRECATED_FUNCTIONAL_TEMPLATE => {
                    set.deprecated_template.no_deprecated_functional_template = true;
                }
                RULE_NO_DEPRECATED_HTML_ELEMENT_IS => {
                    set.deprecated_template.no_deprecated_html_element_is = true;
                }
                RULE_NO_DEPRECATED_INLINE_TEMPLATE => {
                    set.deprecated_template.no_deprecated_inline_template = true;
                }
                RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP => {
                    let opts =
                        find_options(rule_options, RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP)
                            .map(NoDeprecatedRouterLinkTagPropOptions::from_raw)
                            .transpose()?
                            .unwrap_or_default();
                    set.deprecated_template.no_deprecated_router_link_tag_prop = Some(opts);
                }
                RULE_NO_DEPRECATED_SCOPE_ATTRIBUTE => {
                    set.deprecated_template.no_deprecated_scope_attribute = true;
                }
                RULE_NO_DEPRECATED_SLOT_ATTRIBUTE => {
                    let opts = find_options(rule_options, RULE_NO_DEPRECATED_SLOT_ATTRIBUTE)
                        .map(NoDeprecatedSlotAttributeOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.deprecated_template.no_deprecated_slot_attribute = Some(opts);
                }
                RULE_NO_DEPRECATED_SLOT_SCOPE_ATTRIBUTE => {
                    set.deprecated_template.no_deprecated_slot_scope_attribute = true;
                }
                RULE_NO_DEPRECATED_V_BIND_SYNC => {
                    set.deprecated_template.no_deprecated_v_bind_sync = true;
                }
                RULE_NO_DEPRECATED_V_IS => set.deprecated_template.no_deprecated_v_is = true,
                RULE_NO_DEPRECATED_V_ON_NATIVE_MODIFIER => {
                    set.deprecated_template.no_deprecated_v_on_native_modifier = true;
                }
                RULE_NO_DEPRECATED_V_ON_NUMBER_MODIFIERS => {
                    set.deprecated_template.no_deprecated_v_on_number_modifiers = true;
                }
                RULE_NO_V_HTML => {
                    let opts = find_options(rule_options, RULE_NO_V_HTML)
                        .map(NoVHtmlOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.class_and_directive.no_v_html = Some(opts);
                }
                RULE_NO_V_TEXT => set.class_and_directive.no_v_text = true,
                RULE_NO_TEMPLATE_TARGET_BLANK => {
                    let opts = find_options(rule_options, RULE_NO_TEMPLATE_TARGET_BLANK)
                        .map(NoTemplateTargetBlankOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.class_and_directive.no_template_target_blank = Some(opts);
                }
                RULE_NO_MULTIPLE_OBJECTS_IN_CLASS => {
                    set.class_and_directive.no_multiple_objects_in_class = true;
                }
                RULE_NO_DUPLICATE_CLASS_NAMES => {
                    set.class_and_directive.no_duplicate_class_names = true;
                }
                RULE_PREFER_SEPARATE_STATIC_CLASS => {
                    set.class_and_directive.prefer_separate_static_class = true;
                }
                RULE_NO_ROOT_V_IF => set.class_and_directive.no_root_v_if = true,
                RULE_USE_V_ON_EXACT => set.class_and_directive.use_v_on_exact = true,
                RULE_BLOCK_LANG => {
                    let opts = find_options(rule_options, RULE_BLOCK_LANG)
                        .map(BlockLangOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.sfc_block.block_lang = Some(opts);
                }
                RULE_BLOCK_ORDER => {
                    let opts = find_options(rule_options, RULE_BLOCK_ORDER)
                        .map(BlockOrderOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.sfc_block.block_order = Some(opts);
                }
                RULE_ENFORCE_STYLE_ATTRIBUTE => {
                    let opts = find_options(rule_options, RULE_ENFORCE_STYLE_ATTRIBUTE)
                        .map(EnforceStyleAttributeOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.sfc_block.enforce_style_attribute = Some(opts);
                }
                RULE_MAX_LINES_PER_BLOCK => {
                    let opts = find_options(rule_options, RULE_MAX_LINES_PER_BLOCK)
                        .map(MaxLinesPerBlockOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.sfc_block.max_lines_per_block = Some(opts);
                }
                RULE_MAX_TEMPLATE_DEPTH => {
                    let opts = find_options(rule_options, RULE_MAX_TEMPLATE_DEPTH)
                        .map(MaxTemplateDepthOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.sfc_block.max_template_depth = Some(opts);
                }
                RULE_NO_CONTENT_OUTSIDE_BLOCK => set.sfc_block.no_content_outside_block = true,
                RULE_NO_EMPTY_COMPONENT_BLOCK => set.sfc_block.no_empty_component_block = true,
                RULE_NO_RESTRICTED_BLOCK => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_BLOCK)
                        .map(NoRestrictedBlockOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.sfc_block.no_restricted_block = Some(opts);
                }
                multi_word_component_names::RULE_NAME => {
                    let opts =
                        find_options(rule_options, multi_word_component_names::RULE_NAME)
                            .map(MultiWordComponentNamesOptions::from_raw)
                            .transpose()?
                            .unwrap_or_default();
                    set.multi_word_component_names = Some(opts);
                }
                RULE_HTML_BUTTON_HAS_TYPE => {
                    let opts = find_options(rule_options, RULE_HTML_BUTTON_HAS_TYPE)
                        .map(HtmlButtonHasTypeOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.html_style.html_button_has_type = Some(opts);
                }
                RULE_HTML_END_TAGS => set.html_style.html_end_tags = true,
                RULE_HTML_QUOTES => {
                    let opts = find_options(rule_options, RULE_HTML_QUOTES)
                        .map(HtmlQuotesOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.html_style.html_quotes = Some(opts);
                }
                RULE_HTML_SELF_CLOSING => {
                    let opts = find_options(rule_options, RULE_HTML_SELF_CLOSING)
                        .map(HtmlSelfClosingOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.html_style.html_self_closing = Some(opts);
                }
                RULE_NO_NEGATED_V_IF_CONDITION => set.html_style.no_negated_v_if_condition = true,
                RULE_NO_USELESS_MUSTACHES => {
                    let opts = find_options(rule_options, RULE_NO_USELESS_MUSTACHES)
                        .map(UselessStringOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.html_style.no_useless_mustaches = Some(opts);
                }
                RULE_NO_USELESS_TEMPLATE_ATTRIBUTES => {
                    set.html_style.no_useless_template_attributes = true;
                }
                RULE_NO_USELESS_V_BIND => {
                    let opts = find_options(rule_options, RULE_NO_USELESS_V_BIND)
                        .map(UselessStringOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.html_style.no_useless_v_bind = Some(opts);
                }
                RULE_NO_LITERALS_IN_TEMPLATE => {
                    let opts = find_options(rule_options, RULE_NO_LITERALS_IN_TEMPLATE)
                        .map(NoLiteralsInTemplateOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.html_style.no_literals_in_template = Some(opts);
                }
                RULE_NO_MULTI_SPACES => {
                    let opts = find_options(rule_options, RULE_NO_MULTI_SPACES)
                        .map(NoMultiSpacesOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.html_style.no_multi_spaces = Some(opts);
                }
                RULE_MUSTACHE_INTERPOLATION_SPACING => {
                    let opts = find_options(rule_options, RULE_MUSTACHE_INTERPOLATION_SPACING)
                        .map(MustacheSpacingStyle::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.html_style.mustache_interpolation_spacing = Some(opts);
                }
                RULE_ATTRIBUTE_HYPHENATION => {
                    let opts = find_options(rule_options, RULE_ATTRIBUTE_HYPHENATION)
                        .map(AttributeHyphenationOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.directive_style.attribute_hyphenation = Some(opts);
                }
                RULE_V_BIND_STYLE => {
                    let opts = find_options(rule_options, RULE_V_BIND_STYLE)
                        .map(VBindStyleOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.directive_style.v_bind_style = Some(opts);
                }
                RULE_V_ON_STYLE => {
                    let opts = find_options(rule_options, RULE_V_ON_STYLE)
                        .map(VOnStyleOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.directive_style.v_on_style = Some(opts);
                }
                RULE_V_SLOT_STYLE => {
                    let opts = find_options(rule_options, RULE_V_SLOT_STYLE)
                        .map(VSlotStyleOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.directive_style.v_slot_style = Some(opts);
                }
                RULE_V_ON_EVENT_HYPHENATION => {
                    let opts = find_options(rule_options, RULE_V_ON_EVENT_HYPHENATION)
                        .map(VOnEventHyphenationOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.directive_style.v_on_event_hyphenation = Some(opts);
                }
                RULE_SLOT_NAME_CASING => {
                    let opts = find_options(rule_options, RULE_SLOT_NAME_CASING)
                        .map(SlotNameCasingOption::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.directive_style.slot_name_casing = Some(opts);
                }
                RULE_THIS_IN_TEMPLATE => {
                    let opts = find_options(rule_options, RULE_THIS_IN_TEMPLATE)
                        .map(ThisInTemplateMode::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.directive_style.this_in_template = Some(opts);
                }
                RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND => {
                    let opts = find_options(rule_options, RULE_PREFER_TRUE_ATTRIBUTE_SHORTHAND)
                        .map(PreferTrueAttributeShorthandOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.directive_style.prefer_true_attribute_shorthand = Some(opts);
                }
                RULE_PREFER_V_MODEL => set.directive_style.prefer_v_model = true,
                RULE_NO_RESTRICTED_CLASS => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_CLASS)
                        .map(NoRestrictedClassOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.no_restricted_class = Some(opts);
                }
                RULE_NO_RESTRICTED_HTML_ELEMENTS => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_HTML_ELEMENTS)
                        .map(NoRestrictedHtmlElementsOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.no_restricted_html_elements = Some(opts);
                }
                RULE_NO_RESTRICTED_STATIC_ATTRIBUTE => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_STATIC_ATTRIBUTE)
                        .map(NoRestrictedStaticAttributeOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.no_restricted_static_attribute = Some(opts);
                }
                RULE_NO_RESTRICTED_V_BIND => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_V_BIND)
                        .map(NoRestrictedVBindOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.no_restricted_v_bind = Some(opts);
                }
                RULE_NO_RESTRICTED_V_ON => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_V_ON)
                        .map(NoRestrictedVOnOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.no_restricted_v_on = Some(opts);
                }
                RULE_NO_STATIC_INLINE_STYLES => {
                    let opts = find_options(rule_options, RULE_NO_STATIC_INLINE_STYLES)
                        .map(NoStaticInlineStylesOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.no_static_inline_styles = Some(opts);
                }
                RULE_NO_BARE_STRINGS_IN_TEMPLATE => {
                    let opts = find_options(rule_options, RULE_NO_BARE_STRINGS_IN_TEMPLATE)
                        .map(NoBareStringsOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.no_bare_strings_in_template = Some(opts);
                }
                RULE_NO_IRREGULAR_WHITESPACE => {
                    let opts = find_options(rule_options, RULE_NO_IRREGULAR_WHITESPACE)
                        .map(NoIrregularWhitespaceOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.no_irregular_whitespace = Some(opts);
                }
                RULE_COMPONENT_NAME_IN_TEMPLATE_CASING => {
                    let opts = find_options(rule_options, RULE_COMPONENT_NAME_IN_TEMPLATE_CASING)
                        .map(ComponentNameInTemplateCasingOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_restriction.component_name_in_template_casing = Some(opts);
                }
                attributes_order::RULE_NAME => {
                    let opts = find_options(rule_options, attributes_order::RULE_NAME)
                        .map(AttributesOrderOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.attributes_order = Some(opts);
                }
                RULE_NO_TEMPLATE_SHADOW => {
                    let opts = find_options(rule_options, RULE_NO_TEMPLATE_SHADOW)
                        .map(NoTemplateShadowOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.no_template_shadow = Some(opts);
                }
                RULE_V_ON_HANDLER_STYLE => {
                    let opts = find_options(rule_options, RULE_V_ON_HANDLER_STYLE)
                        .map(VOnHandlerStyleOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.v_on_handler_style = Some(opts);
                }
                RULE_CAMELCASE => {
                    let opts = find_options(rule_options, RULE_CAMELCASE)
                        .map(CamelcaseOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.camelcase = Some(opts);
                }
                RULE_DOT_NOTATION => {
                    let opts = find_options(rule_options, RULE_DOT_NOTATION)
                        .map(DotNotationOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.dot_notation = Some(opts);
                }
                RULE_EQEQEQ => {
                    let opts = find_options(rule_options, RULE_EQEQEQ)
                        .map(EqeqeqOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.eqeqeq = Some(opts);
                }
                RULE_NO_CONSOLE => {
                    let opts = find_options(rule_options, RULE_NO_CONSOLE)
                        .map(NoConsoleOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.no_console = Some(opts);
                }
                RULE_NO_CONSTANT_CONDITION => {
                    let opts = find_options(rule_options, RULE_NO_CONSTANT_CONDITION)
                        .map(NoConstantConditionOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.no_constant_condition = Some(opts);
                }
                RULE_NO_EMPTY_PATTERN => {
                    let opts = find_options(rule_options, RULE_NO_EMPTY_PATTERN)
                        .map(NoEmptyPatternOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.no_empty_pattern = Some(opts);
                }
                RULE_NO_IMPLICIT_COERCION => {
                    let opts = find_options(rule_options, RULE_NO_IMPLICIT_COERCION)
                        .map(NoImplicitCoercionOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.no_implicit_coercion = Some(opts);
                }
                RULE_NO_LOSS_OF_PRECISION => set.template_expr.no_loss_of_precision = true,
                RULE_NO_NEGATED_CONDITION => set.template_expr.no_negated_condition = true,
                RULE_NO_RESTRICTED_SYNTAX => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_SYNTAX)
                        .map(NoRestrictedSyntaxOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.no_restricted_syntax = Some(opts);
                }
                RULE_NO_SPARSE_ARRAYS => set.template_expr.no_sparse_arrays = true,
                RULE_NO_USELESS_CONCAT => set.template_expr.no_useless_concat = true,
                RULE_OBJECT_SHORTHAND => {
                    let opts = find_options(rule_options, RULE_OBJECT_SHORTHAND)
                        .map(ObjectShorthandOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.object_shorthand = Some(opts);
                }
                RULE_PREFER_TEMPLATE => set.template_expr.prefer_template = true,
                RULE_QUOTE_PROPS => {
                    let opts = find_options(rule_options, RULE_QUOTE_PROPS)
                        .map(QuotePropsOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_expr.quote_props = Some(opts);
                }
                RULE_COMPONENT_API_STYLE => {
                    let opts = find_options(rule_options, RULE_COMPONENT_API_STYLE)
                        .map(ComponentApiStyleOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.script_component.component_api_style = Some(opts);
                }
                RULE_DEFINE_MACROS_ORDER => {
                    let opts = find_options(rule_options, RULE_DEFINE_MACROS_ORDER)
                        .map(DefineMacrosOrderOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.script_component.define_macros_order = Some(opts);
                }
                RULE_ORDER_IN_COMPONENTS => {
                    let opts = find_options(rule_options, RULE_ORDER_IN_COMPONENTS)
                        .map(OrderInComponentsOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.script_component.order_in_components = Some(opts);
                }
                RULE_MATCH_COMPONENT_FILE_NAME => {
                    let opts = find_options(rule_options, RULE_MATCH_COMPONENT_FILE_NAME)
                        .map(MatchComponentFileNameOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.script_component.match_component_file_name = Some(opts);
                }
                RULE_REQUIRE_EXPOSE => set.script_component.require_expose = true,
                RULE_SORT_KEYS => {
                    let opts = find_options(rule_options, RULE_SORT_KEYS)
                        .map(SortKeysOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.script_component.sort_keys = Some(opts);
                }
                RULE_NO_REF_AS_OPERAND => set.script_reactivity.ref_as_operand = true,
                RULE_NO_REF_OBJECT_REACTIVITY_LOSS => {
                    set.script_reactivity.ref_object_reactivity_loss = true;
                }
                RULE_NO_RESTRICTED_CALL_AFTER_AWAIT => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_CALL_AFTER_AWAIT)
                        .map(NoRestrictedCallAfterAwaitOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.script_reactivity.restricted_call_after_await = Some(opts);
                }
                RULE_NO_RESTRICTED_CUSTOM_EVENT => {
                    let opts = find_options(rule_options, RULE_NO_RESTRICTED_CUSTOM_EVENT)
                        .map(NoRestrictedCustomEventOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.script_reactivity.restricted_custom_event = Some(opts);
                }
                RULE_NO_SETUP_PROPS_REACTIVITY_LOSS => {
                    set.script_reactivity.setup_props_reactivity_loss = true;
                }
                RULE_CUSTOM_EVENT_NAME_CASING => {
                    let opts = find_options(rule_options, RULE_CUSTOM_EVENT_NAME_CASING)
                        .map(CustomEventNameCasingOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_emit.custom_event_name_casing = Some(opts);
                }
                RULE_NO_SHADOW_NATIVE_EVENTS => {
                    set.cross_block_emit.no_shadow_native_events = true;
                }
                RULE_NO_UNUSED_EMIT_DECLARATIONS => {
                    set.cross_block_emit.no_unused_emit_declarations = true;
                }
                RULE_PREFER_SINGLE_EVENT_PAYLOAD => {
                    set.cross_block_emit.prefer_single_event_payload = true;
                }
                RULE_REQUIRE_EXPLICIT_EMITS => {
                    let opts = find_options(rule_options, RULE_REQUIRE_EXPLICIT_EMITS)
                        .map(RequireExplicitEmitsOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_emit.require_explicit_emits = Some(opts);
                }
                RULE_NO_DEPRECATED_DOLLAR_LISTENERS_API => {
                    set.cross_block_misc.no_deprecated_dollar_listeners_api = true;
                }
                RULE_NO_DEPRECATED_DOLLAR_SCOPEDSLOTS_API => {
                    set.cross_block_misc.no_deprecated_dollar_scopedslots_api = true;
                }
                RULE_NO_DUPLICATE_ATTR_INHERITANCE => {
                    let opts = find_options(rule_options, RULE_NO_DUPLICATE_ATTR_INHERITANCE)
                        .map(NoDuplicateAttrInheritanceOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_misc.no_duplicate_attr_inheritance = Some(opts);
                }
                RULE_NO_UNDEF_COMPONENTS => {
                    let opts = find_options(rule_options, RULE_NO_UNDEF_COMPONENTS)
                        .map(NoUndefComponentsOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_misc.no_undef_components = Some(opts);
                }
                RULE_NO_UNDEF_DIRECTIVES => {
                    let opts = find_options(rule_options, RULE_NO_UNDEF_DIRECTIVES)
                        .map(NoUndefDirectivesOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_misc.no_undef_directives = Some(opts);
                }
                RULE_NO_UNUSED_COMPONENTS => {
                    let opts = find_options(rule_options, RULE_NO_UNUSED_COMPONENTS)
                        .map(NoUnusedComponentsOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_misc.no_unused_components = Some(opts);
                }
                RULE_NO_UNUSED_VARS => {
                    let opts = find_options(rule_options, RULE_NO_UNUSED_VARS)
                        .map(NoUnusedVarsOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_misc.no_unused_vars = Some(opts);
                }
                RULE_REQUIRE_EXPLICIT_SLOTS => {
                    set.cross_block_misc.require_explicit_slots = true;
                }
                RULE_REQUIRE_TYPED_OBJECT_PROP => {
                    set.cross_block_misc.require_typed_object_prop = true;
                }
                RULE_PREFER_USE_TEMPLATE_REF => {
                    set.cross_block_misc.prefer_use_template_ref = true;
                }
                RULE_NO_UNUSED_REFS => {
                    set.cross_block_misc.no_unused_refs = true;
                }
                RULE_NO_MUTATING_PROPS => {
                    let opts = find_options(rule_options, RULE_NO_MUTATING_PROPS)
                        .map(NoMutatingPropsOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_property.no_mutating_props = Some(opts);
                }
                RULE_NO_UNDEF_PROPERTIES => {
                    let opts = find_options(rule_options, RULE_NO_UNDEF_PROPERTIES)
                        .map(NoUndefPropertiesOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_property.no_undef_properties = Some(opts);
                }
                RULE_NO_UNUSED_PROPERTIES => {
                    let opts = find_options(rule_options, RULE_NO_UNUSED_PROPERTIES)
                        .map(NoUnusedPropertiesOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.cross_block_property.no_unused_properties = Some(opts);
                }
                RULE_NO_USE_COMPUTED_LIKE_METHOD => {
                    set.cross_block_property.no_use_computed_like_method = true;
                }
                no_unsupported_features::RULE_NAME => {
                    let opts = find_options(rule_options, no_unsupported_features::RULE_NAME)
                        .map(NoUnsupportedFeaturesOptions::from_eslint)
                        .transpose()?
                        .unwrap_or_default();
                    set.no_unsupported_features = Some(opts);
                }
                RULE_VALID_V_CLOAK => set.valid_directives.valid_v_cloak = true,
                RULE_VALID_V_ONCE => set.valid_directives.valid_v_once = true,
                RULE_VALID_V_PRE => set.valid_directives.valid_v_pre = true,
                RULE_VALID_V_HTML => set.valid_directives.valid_v_html = true,
                RULE_VALID_V_TEXT => set.valid_directives.valid_v_text = true,
                RULE_VALID_V_SHOW => set.valid_directives.valid_v_show = true,
                RULE_VALID_V_IF => set.valid_directives.valid_v_if = true,
                RULE_VALID_V_ELSE_IF => set.valid_directives.valid_v_else_if = true,
                RULE_VALID_V_ELSE => set.valid_directives.valid_v_else = true,
                RULE_VALID_V_IS => set.valid_directives.valid_v_is = true,
                RULE_VALID_V_MEMO => set.valid_directives.valid_v_memo = true,
                RULE_JSX_USES_VARS => {
                    // Oxc tracks JSX variable usage natively; kept for ESLint config compatibility.
                }
                RULE_VALID_V_BIND => set.valid_directives.valid_v_bind = true,
                unknown => {
                    return Err(format!("Unknown native oxc_vue rule '{unknown}'."));
                }
            }
        }
        Ok(set)
    }

    pub const fn is_empty(&self) -> bool {
        self.attributes_order.is_none()
            && !self.class_and_directive.any_enabled()
            && !self.cross_block_emit.any_enabled()
            && !self.cross_block_misc.any_enabled()
            && !self.cross_block_property.any_enabled()
            && !self.deprecated_template.any_enabled()
            && !self.directive_style.any_enabled()
            && !self.html_style.any_enabled()
            && self.multi_word_component_names.is_none()
            && self.no_deprecated_html_elements.is_none()
            && !self.no_dollar_el
            && !self.no_dupe_v_else_if
            && self.no_parsing_error.is_none()
            && self.no_template_shadow.is_none()
            && self.no_unsupported_features.is_none()
            && !self.prefer_define_options
            && self.require_name_property.is_none()
            && self.restricted_component_names.is_none()
            && !self.script_component.any_enabled()
            && !self.script_reactivity.any_enabled()
            && !self.sfc_block.any_enabled()
            && !self.static_class_names_order
            && !self.template_essential.any_enabled()
            && !self.template_expr.any_enabled()
            && !self.template_restriction.any_enabled()
            && self.v_on_handler_style.is_none()
            && self.v_for_delimiter_style.is_none()
            && !self.v_for_rules.any_enabled()
            && !self.v_if_else_key
            && !self.valid_attribute_name
            && !self.valid_directives.any_enabled()
            && !self.valid_template_root
            && self.valid_v_for.is_none()
            && !self.valid_v_model
            && self.valid_v_on.is_none()
            && self.valid_v_slot.is_none()
    }

    pub const fn has_module_rules(&self) -> bool {
        self.multi_word_component_names.is_some()
            || self.require_name_property.is_some()
            || self.template_restriction.no_irregular_whitespace.is_some()
            || self.script_component.any_enabled()
            || self.script_reactivity.any_enabled()
            || self.cross_block_emit.any_enabled()
            || self.cross_block_misc.no_deprecated_dollar_listeners_api
            || self.cross_block_misc.no_deprecated_dollar_scopedslots_api
            || self.cross_block_misc.require_typed_object_prop
            || self.cross_block_property.any_enabled()
    }
}

/// Run all enabled native `oxc_vue` rules on a single `.vue` source file.
///
/// Returns AST-verified HTML comment spans (`<!-- ... -->`) outside `<script>`/`<style>` blocks
/// so callers (e.g. `oxc_linter`'s `DisableDirectives`) can handle suppressions uniformly.
pub fn run_native_sfc_rules(
    source: &str,
    filename: &str,
    rule_set: &NativeRuleSet,
    out: &mut Vec<Finding>,
) -> Vec<HtmlCommentSpan> {
    if rule_set.is_empty() {
        return Vec::new();
    }

    let allocator = Allocator::default();
    let doc = SfcDocument::parse(&allocator, source);
    let mut findings = Vec::new();

    if let Some(options) = &rule_set.attributes_order {
        attributes_order::check(&doc, options, &mut findings);
    }
    if rule_set.class_and_directive.any_enabled() {
        class_and_directive_rules::check(&doc, &rule_set.class_and_directive, &mut findings);
    }
    if rule_set.cross_block_emit.any_enabled() {
        cross_block_emit_rules::check_sfc(&doc, filename, &rule_set.cross_block_emit, &mut findings);
    }
    if rule_set.cross_block_misc.any_enabled() {
        cross_block_component_and_slot_rules::check_sfc(
            &doc,
            filename,
            &rule_set.cross_block_misc,
            &mut findings,
        );
    }
    if rule_set.cross_block_property.any_enabled() {
        cross_block_property_rules::check_sfc(
            &doc,
            filename,
            &rule_set.cross_block_property,
            &mut findings,
        );
    }
    if let Some(options) = &rule_set.no_unsupported_features {
        no_unsupported_features::check(&doc, options, &mut findings);
    }
    if rule_set.deprecated_template.any_enabled() {
        deprecated_template_rules::check(&doc, &rule_set.deprecated_template, &mut findings);
    }
    if rule_set.directive_style.any_enabled() {
        directive_style_rules::check(&doc, &rule_set.directive_style, &mut findings);
    }
    if rule_set.html_style.any_enabled() {
        html_style_rules::check(&doc, &rule_set.html_style, &mut findings);
    }
    if let Some(options) = &rule_set.multi_word_component_names {
        multi_word_component_names::check_sfc(&doc, filename, options, &mut findings);
    }
    if let Some(options) = &rule_set.no_template_shadow {
        template_scope_and_handlers::check_no_template_shadow(&doc, options, &mut findings);
    }
    if rule_set.sfc_block.any_enabled() {
        sfc_block_rules::check(&doc, &rule_set.sfc_block, &mut findings);
    }
    if rule_set.template_expr.any_enabled() {
        template_expr_rules::check(&doc, &rule_set.template_expr, &mut findings);
    }
    if rule_set.template_restriction.any_enabled() {
        template_restriction_rules::check_sfc(&doc, &rule_set.template_restriction, &mut findings);
    }
    if let Some(options) = &rule_set.v_on_handler_style {
        template_scope_and_handlers::check_v_on_handler_style(&doc, options, &mut findings);
    }
    if let Some(options) = &rule_set.no_deprecated_html_elements {
        no_deprecated_html_elements::check(&doc, options, &mut findings);
    }
    if rule_set.no_dollar_el {
        no_dollar_el::check_sfc(&doc, &mut findings);
    }
    if rule_set.no_dupe_v_else_if {
        no_dupe_v_else_if::check(&doc, &mut findings);
    }
    if let Some(options) = &rule_set.no_parsing_error {
        no_parsing_error::check(&doc, options, &mut findings);
    }
    if rule_set.prefer_define_options {
        prefer_define_options::check(&doc, &mut findings);
    }
    if let Some(options) = rule_set.require_name_property {
        require_name_property::check_sfc(&doc, options, &mut findings);
    }
    if let Some(options) = &rule_set.restricted_component_names {
        restricted_component_names::check(&doc, options, &mut findings);
    }
    if rule_set.script_component.any_enabled() {
        script_component_rules::check_sfc(&doc, filename, &rule_set.script_component, &mut findings);
    }
    if rule_set.script_reactivity.any_enabled() {
        script_reactivity_and_calls::check_sfc(
            &doc,
            filename,
            &rule_set.script_reactivity,
            &mut findings,
        );
    }
    if rule_set.static_class_names_order {
        static_class_names_order::check(&doc, &mut findings);
    }
    if rule_set.template_essential.any_enabled() {
        template_essential_rules::check(&doc, &rule_set.template_essential, &mut findings);
    }
    if let Some(style) = rule_set.v_for_delimiter_style {
        v_for_delimiter_style::check(&doc, style, &mut findings);
    }
    if rule_set.v_for_rules.any_enabled() {
        v_for_rules::check(&doc, rule_set.v_for_rules, &mut findings);
    }
    if rule_set.v_if_else_key {
        v_if_else_key::check(&doc, &mut findings);
    }
    if rule_set.valid_attribute_name {
        valid_attribute_name::check(&doc, &mut findings);
    }
    if rule_set.valid_directives.any_enabled() {
        valid_directives::check(&doc, rule_set.valid_directives, &mut findings);
    }
    if rule_set.valid_template_root {
        valid_template_root::check(&doc, &mut findings);
    }
    if let Some(options) = rule_set.valid_v_for {
        valid_v_for::check(&doc, options, &mut findings);
    }
    if rule_set.valid_v_model {
        valid_v_model::check(&doc, &mut findings);
    }
    if let Some(options) = &rule_set.valid_v_on {
        valid_v_on::check(&doc, options, &mut findings);
    }
    if let Some(options) = rule_set.valid_v_slot {
        valid_v_slot::check(&doc, options, &mut findings);
    }

    let html_comments = crate::sfc::html_comment_spans(&doc)
        .into_iter()
        .map(|(comment, body)| HtmlCommentSpan {
            comment_start: comment.start,
            comment_end: comment.end,
            body_start: body.start,
            body_end: body.end,
        })
        .collect();

    out.extend(findings);
    html_comments
}

/// Run enabled native `oxc_vue` rules that also apply to standalone `.js`/`.ts` modules.
pub fn run_native_module_rules(
    source: &str,
    filename: &str,
    rule_set: &NativeRuleSet,
    out: &mut Vec<Finding>,
) {
    if !rule_set.has_module_rules() {
        return;
    }
    if rule_set.template_restriction.no_irregular_whitespace.is_some() {
        template_restriction_rules::check_module(
            source,
            filename,
            &rule_set.template_restriction,
            out,
        );
    }

    let needs_ast = rule_set.multi_word_component_names.is_some()
        || rule_set.require_name_property.is_some()
        || rule_set.script_component.any_enabled()
        || rule_set.script_reactivity.any_enabled()
        || rule_set.cross_block_emit.any_enabled()
        || rule_set.cross_block_misc.no_deprecated_dollar_listeners_api
        || rule_set.cross_block_misc.no_deprecated_dollar_scopedslots_api
        || rule_set.cross_block_misc.require_typed_object_prop
        || rule_set.cross_block_property.any_enabled();
    if !needs_ast {
        return;
    }

    let allocator = Allocator::default();
    let parsed =
        oxc_parser::Source::from_str(source, crate::expr::module_source_type(filename), &allocator)
            .parse();
    if !parsed.diagnostics.is_empty() {
        return;
    }
    let program = &parsed.program;

    if let Some(options) = &rule_set.multi_word_component_names {
        multi_word_component_names::check_module(program, options, out);
    }
    if rule_set.require_name_property.is_some() {
        require_name_property::check_module(program, out);
    }
    if rule_set.script_component.any_enabled() {
        script_component_rules::check_module(
            program,
            source,
            filename,
            &rule_set.script_component,
            out,
        );
    }
    if rule_set.script_reactivity.any_enabled() {
        script_reactivity_and_calls::check_module(
            program,
            source,
            filename,
            &rule_set.script_reactivity,
            out,
        );
    }
    if rule_set.cross_block_emit.any_enabled() {
        cross_block_emit_rules::check_module(program, filename, &rule_set.cross_block_emit, out);
    }
    if rule_set.cross_block_misc.any_enabled() {
        cross_block_component_and_slot_rules::check_module(
            program,
            filename,
            &rule_set.cross_block_misc,
            out,
        );
    }
    if rule_set.cross_block_property.any_enabled() {
        cross_block_property_rules::check_module(
            program,
            source,
            filename,
            &rule_set.cross_block_property,
            out,
        );
    }
}

fn find_options<'a>(rule_options: &'a [(String, Vec<Value>)], rule: &str) -> Option<&'a [Value]> {
    rule_options.iter().find_map(|(name, raw)| (name == rule).then_some(raw.as_slice()))
}

fn parse_no_parsing_error_options(raw: &[Value]) -> Result<NoParsingErrorOptions, String> {
    if raw.is_empty() {
        return Ok(NoParsingErrorOptions::default());
    }
    if raw.len() > 1 {
        return Err(format!("Expected at most 1 option, received {}.", raw.len()));
    }
    serde_json::from_value::<NoParsingErrorOptions>(raw[0].clone())
        .map_err(|error| error.to_string())
}

fn parse_v_for_delimiter_style_options(raw: &[Value]) -> Result<VForDelimiterStyle, String> {
    if raw.is_empty() {
        return Ok(VForDelimiterStyle::default());
    }
    if raw.len() > 1 {
        return Err(format!("Expected at most 1 option, received {}.", raw.len()));
    }
    serde_json::from_value::<VForDelimiterStyle>(raw[0].clone()).map_err(|error| error.to_string())
}
