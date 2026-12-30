//! Native `oxc_vue` template & SFC rules.

pub mod class_and_directive_rules;
pub mod deprecated_template_rules;
pub mod no_deprecated_html_elements;
pub mod no_dollar_el;
pub mod no_dupe_v_else_if;
pub mod no_parsing_error;
pub mod no_v_model_argument;
pub mod prefer_define_options;
pub mod require_name_property;
pub mod restricted_component_names;
pub mod static_class_names_order;
pub mod template_essential_rules;
pub mod v_for_delimiter_style;
pub mod v_for_rules;
pub mod v_if_else_key;
pub mod valid_attribute_name;
pub mod valid_directives;
pub mod valid_template_root;
pub mod valid_v_bind_sync;
pub mod valid_v_for;
pub mod valid_v_model;
pub mod valid_v_on;
pub mod valid_v_slot;

use oxc_allocator::Allocator;
use serde_json::Value;

use crate::{
    Finding, html_errors::NoParsingErrorOptions, sfc::SfcDocument, suppressions::SuppressionMap,
};
use class_and_directive_rules::{
    ClassAndDirectiveConfig, NoTemplateTargetBlankOptions, NoVHtmlOptions,
    RULE_NO_CUSTOM_MODIFIERS_ON_V_MODEL, RULE_NO_DUPLICATE_CLASS_NAMES,
    RULE_NO_MULTIPLE_OBJECTS_IN_CLASS, RULE_NO_ROOT_V_IF, RULE_NO_TEMPLATE_TARGET_BLANK,
    RULE_NO_V_HTML, RULE_NO_V_TEXT, RULE_PREFER_SEPARATE_STATIC_CLASS, RULE_USE_V_ON_EXACT,
};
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
use no_deprecated_html_elements::NoDeprecatedHtmlElementsOptions;
use require_name_property::RequireNamePropertyOptions;
use restricted_component_names::RestrictedComponentNamesOptions;
use template_essential_rules::{
    NoChildContentOptions, NoDuplicateAttributesOptions, NoLoneTemplateOptions,
    NoMultipleTemplateRootOptions, NoVTextVHtmlOnComponentOptions, RULE_NO_CHILD_CONTENT,
    RULE_NO_DUPLICATE_ATTRIBUTES, RULE_NO_LONE_TEMPLATE, RULE_NO_MULTIPLE_TEMPLATE_ROOT,
    RULE_NO_TEMPLATE_KEY, RULE_NO_TEXTAREA_MUSTACHE, RULE_NO_V_TEXT_V_HTML_ON_COMPONENT,
    RULE_REQUIRE_COMPONENT_IS, RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION,
    RequireToggleInsideTransitionOptions, TemplateEssentialConfig,
};
use v_for_delimiter_style::VForDelimiterStyle;
use v_for_rules::{
    NoUseVIfWithVForOptions, RULE_NO_USE_V_ELSE_WITH_V_FOR, RULE_NO_USE_V_IF_WITH_V_FOR,
    RULE_NO_V_FOR_TEMPLATE_KEY, RULE_NO_V_FOR_TEMPLATE_KEY_ON_CHILD, RULE_REQUIRE_V_FOR_KEY,
    VForRuleConfig,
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
            | no_v_model_argument::RULE_NAME
            | prefer_define_options::RULE_NAME
            | require_name_property::RULE_NAME
            | restricted_component_names::RULE_NAME
            | static_class_names_order::RULE_NAME
            | v_for_delimiter_style::RULE_NAME
            | v_if_else_key::RULE_NAME
            | valid_attribute_name::RULE_NAME
            | valid_template_root::RULE_NAME
            | valid_v_bind_sync::RULE_NAME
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
            | RULE_NO_V_FOR_TEMPLATE_KEY
            | RULE_NO_V_FOR_TEMPLATE_KEY_ON_CHILD
            | RULE_NO_DUPLICATE_ATTRIBUTES
            | RULE_NO_LONE_TEMPLATE
            | RULE_NO_MULTIPLE_TEMPLATE_ROOT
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
            | RULE_NO_CUSTOM_MODIFIERS_ON_V_MODEL
            | RULE_NO_V_HTML
            | RULE_NO_V_TEXT
            | RULE_NO_TEMPLATE_TARGET_BLANK
            | RULE_NO_MULTIPLE_OBJECTS_IN_CLASS
            | RULE_NO_DUPLICATE_CLASS_NAMES
            | RULE_PREFER_SEPARATE_STATIC_CLASS
            | RULE_NO_ROOT_V_IF
            | RULE_USE_V_ON_EXACT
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
            | RULE_NO_MULTIPLE_TEMPLATE_ROOT
            | RULE_NO_V_TEXT_V_HTML_ON_COMPONENT
            | RULE_NO_CHILD_CONTENT
            | RULE_REQUIRE_TOGGLE_INSIDE_TRANSITION
            | RULE_NO_DEPRECATED_ROUTER_LINK_TAG_PROP
            | RULE_NO_DEPRECATED_SLOT_ATTRIBUTE
            | RULE_NO_V_HTML
            | RULE_NO_TEMPLATE_TARGET_BLANK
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
        RULE_NO_MULTIPLE_TEMPLATE_ROOT => NoMultipleTemplateRootOptions::from_raw(raw).map(|_| ()),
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
        _ => Err("This rule does not accept configuration options.".to_string()),
    }
}

/// Configured native rules to execute on each `.vue` SFC (and applicable JS/TS modules).
#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "one enable bit per native rule without options")]
pub struct NativeRuleSet {
    pub class_and_directive: ClassAndDirectiveConfig,
    pub deprecated_template: DeprecatedTemplateConfig,
    pub no_deprecated_html_elements: Option<NoDeprecatedHtmlElementsOptions>,
    pub no_dollar_el: bool,
    pub no_dupe_v_else_if: bool,
    pub no_parsing_error: Option<NoParsingErrorOptions>,
    pub no_v_model_argument: bool,
    pub prefer_define_options: bool,
    pub require_name_property: Option<RequireNamePropertyOptions>,
    pub restricted_component_names: Option<RestrictedComponentNamesOptions>,
    pub static_class_names_order: bool,
    pub template_essential: TemplateEssentialConfig,
    pub v_for_delimiter_style: Option<VForDelimiterStyle>,
    pub v_for_rules: VForRuleConfig,
    pub v_if_else_key: bool,
    pub valid_attribute_name: bool,
    pub valid_directives: ValidDirectiveFlags,
    pub valid_template_root: bool,
    pub valid_v_bind_sync: bool,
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
                no_v_model_argument::RULE_NAME => set.no_v_model_argument = true,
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
                valid_v_bind_sync::RULE_NAME => set.valid_v_bind_sync = true,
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
                RULE_NO_V_FOR_TEMPLATE_KEY => set.v_for_rules.no_v_for_template_key = true,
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
                RULE_NO_MULTIPLE_TEMPLATE_ROOT => {
                    let opts = find_options(rule_options, RULE_NO_MULTIPLE_TEMPLATE_ROOT)
                        .map(NoMultipleTemplateRootOptions::from_raw)
                        .transpose()?
                        .unwrap_or_default();
                    set.template_essential.no_multiple_template_root = Some(opts);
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
                RULE_NO_CUSTOM_MODIFIERS_ON_V_MODEL => {
                    set.class_and_directive.no_custom_modifiers_on_v_model = true;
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
                RULE_VALID_V_BIND => set.valid_directives.valid_v_bind = true,
                _ => {}
            }
        }
        Ok(set)
    }

    pub const fn is_empty(&self) -> bool {
        !self.class_and_directive.any_enabled()
            && !self.deprecated_template.any_enabled()
            && self.no_deprecated_html_elements.is_none()
            && !self.no_dollar_el
            && !self.no_dupe_v_else_if
            && self.no_parsing_error.is_none()
            && !self.no_v_model_argument
            && !self.prefer_define_options
            && self.require_name_property.is_none()
            && self.restricted_component_names.is_none()
            && !self.static_class_names_order
            && !self.template_essential.any_enabled()
            && self.v_for_delimiter_style.is_none()
            && !self.v_for_rules.any_enabled()
            && !self.v_if_else_key
            && !self.valid_attribute_name
            && !self.valid_directives.any_enabled()
            && !self.valid_template_root
            && !self.valid_v_bind_sync
            && self.valid_v_for.is_none()
            && !self.valid_v_model
            && self.valid_v_on.is_none()
            && self.valid_v_slot.is_none()
    }
}

/// Run all enabled native `oxc_vue` rules on a single `.vue` source file.
pub fn run_native_sfc_rules(source: &str, rule_set: &NativeRuleSet, out: &mut Vec<Finding>) {
    if rule_set.is_empty() {
        return;
    }

    let allocator = Allocator::default();
    let doc = SfcDocument::parse(&allocator, source);
    let mut findings = Vec::new();

    if rule_set.class_and_directive.any_enabled() {
        class_and_directive_rules::check(&doc, &rule_set.class_and_directive, &mut findings);
    }
    if rule_set.deprecated_template.any_enabled() {
        deprecated_template_rules::check(&doc, &rule_set.deprecated_template, &mut findings);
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
    if rule_set.no_v_model_argument {
        no_v_model_argument::check(&doc, &mut findings);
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
    if rule_set.valid_v_bind_sync {
        valid_v_bind_sync::check(&doc, &mut findings);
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

    if !findings.is_empty()
        && let Some(suppressions) = SuppressionMap::parse(source)
    {
        suppressions.retain(&mut findings);
    }

    out.extend(findings);
}

/// Run enabled native `oxc_vue` rules that also apply to standalone `.js`/`.ts` modules.
pub fn run_native_module_rules(
    source: &str,
    filename: &str,
    rule_set: &NativeRuleSet,
    out: &mut Vec<Finding>,
) {
    if rule_set.require_name_property.is_some() {
        require_name_property::check_module(source, filename, out);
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
