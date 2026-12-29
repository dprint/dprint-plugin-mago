use std::borrow::Cow;
use std::ops::Range;
use std::path::Path;

use dprint_core::configuration::NewLineKind;
use dprint_core::configuration::resolve_new_line_kind;
use mago_allocator::LocalArena;
use mago_database::file::File;
use mago_formatter::Formatter;
use mago_formatter::settings::BraceStyle;
use mago_formatter::settings::EndOfLine;
use mago_formatter::settings::FormatSettings;
use mago_formatter::settings::MethodChainBreakingStyle;
use mago_formatter::settings::NullTypeHint;
use mago_formatter::settings::SortOrder;
use mago_php_version::PHPVersion;

use crate::configuration::Configuration;

/// Error that occurred while formatting PHP text.
#[derive(Debug, thiserror::Error)]
pub enum FormatError {
  /// The text could not be parsed as PHP.
  #[error(transparent)]
  Parse(Box<dyn std::error::Error + Send + Sync + 'static>),
  /// The formatted output was not valid UTF-8.
  #[error(transparent)]
  Utf8(#[from] std::str::Utf8Error),
}

pub fn format_text(file_path: &Path, input_text: &str, config: &Configuration) -> Result<Option<String>, FormatError> {
  // Only handle PHP files
  if !is_php_file(file_path) {
    return Ok(None);
  }

  let arena = LocalArena::new();
  let formatter = build_formatter(&arena, config, input_text);

  // mago_formatter::Formatter::format_code requires Cow<'static, [u8]>,
  // so the runtime inputs are converted to owned Vec<u8>.
  let file_name = file_path.to_string_lossy().into_owned().into_bytes();
  let code = input_text.as_bytes().to_vec();
  let formatted = formatter
    .format_code(Cow::Owned(file_name), Cow::Owned(code))
    .map_err(|err| FormatError::Parse(Box::new(err)))?;
  let formatted = std::str::from_utf8(formatted)?;

  if formatted == input_text {
    Ok(None)
  } else {
    Ok(Some(formatted.to_string()))
  }
}

/// Formats the smallest statement or class member enclosing the provided byte range,
/// leaving the rest of the text as it was.
///
/// Use statements expand to their whole group. Returns `None` when there's nothing to
/// change, such as when the range is already formatted, only covers inline HTML, or
/// is in an ignored region.
pub fn format_text_range(
  file_path: &Path,
  input_text: &str,
  range: Range<usize>,
  config: &Configuration,
) -> Result<Option<String>, FormatError> {
  if !is_php_file(file_path) {
    return Ok(None);
  }
  // mago works with u32 offsets, so a range past that can't be in the file
  let (Ok(start), Ok(end)) = (u32::try_from(range.start), u32::try_from(range.end)) else {
    return Ok(None);
  };

  let arena = LocalArena::new();
  let formatter = build_formatter(&arena, config, input_text);

  // File requires Cow<'static, [u8]>, so the runtime inputs are converted to owned Vec<u8>
  let file_name = file_path.to_string_lossy().into_owned().into_bytes();
  let code = input_text.as_bytes().to_vec();
  let file = File::ephemeral(Cow::Owned(file_name), Cow::Owned(code));
  let Some(formatted) = formatter
    .format_range(&file, start..end)
    .map_err(|err| FormatError::Parse(Box::new(err)))?
  else {
    return Ok(None);
  };

  // splice the formatted text into the original text in place of the source it replaces
  let input_bytes = input_text.as_bytes();
  let replaced = formatted.range.start as usize..formatted.range.end as usize;
  let mut output = Vec::with_capacity(input_bytes.len() - replaced.len() + formatted.new_text.len());
  output.extend_from_slice(&input_bytes[..replaced.start]);
  output.extend_from_slice(formatted.new_text);
  output.extend_from_slice(&input_bytes[replaced.end..]);
  let output = String::from_utf8(output).map_err(|err| err.utf8_error())?;
  Ok(Some(output))
}

fn is_php_file(file_path: &Path) -> bool {
  file_path
    .extension()
    .and_then(|ext| ext.to_str())
    .is_some_and(|ext| ext.eq_ignore_ascii_case("php"))
}

fn build_formatter<'arena>(
  arena: &'arena LocalArena,
  config: &Configuration,
  input_text: &str,
) -> Formatter<'arena, LocalArena> {
  let mut settings = build_format_settings(config);
  if config.keep_line_endings {
    settings.end_of_line = match resolve_new_line_kind(input_text, NewLineKind::Auto) {
      "\r\n" => EndOfLine::Crlf,
      _ => EndOfLine::Lf,
    };
  }
  Formatter::new(arena, build_php_version(config), settings)
}

fn build_php_version(config: &Configuration) -> PHPVersion {
  // defaults to the latest version Mago supports, like Mago does
  let latest = PHPVersion::LATEST;
  PHPVersion::new(
    config.php_version_major.map_or(latest.major(), u32::from),
    config.php_version_minor.map_or(latest.minor(), u32::from),
    0,
  )
}

fn build_format_settings(config: &Configuration) -> FormatSettings {
  let mut settings = FormatSettings::default();

  // Core layout settings
  if let Some(print_width) = config.print_width {
    settings.print_width = print_width as usize;
  }
  if let Some(tab_width) = config.tab_width {
    settings.tab_width = tab_width as usize;
  }
  if let Some(use_tabs) = config.use_tabs {
    settings.use_tabs = use_tabs;
  }
  if let Some(ref end_of_line) = config.end_of_line {
    settings.end_of_line = match end_of_line {
      crate::configuration::EndOfLine::Lf => EndOfLine::Lf,
      crate::configuration::EndOfLine::Crlf => EndOfLine::Crlf,
      crate::configuration::EndOfLine::Cr => EndOfLine::Cr,
      crate::configuration::EndOfLine::Auto => EndOfLine::Auto,
    };
  }

  // Quote and punctuation
  if let Some(single_quote) = config.single_quote {
    settings.single_quote = single_quote;
  }
  if let Some(trailing_comma) = config.trailing_comma {
    settings.trailing_comma = trailing_comma;
  }
  if let Some(trailing_comma_in_arguments) = config.trailing_comma_in_arguments {
    settings.trailing_comma_in_arguments = Some(trailing_comma_in_arguments);
  }
  if let Some(remove_trailing_close_tag) = config.remove_trailing_close_tag {
    settings.remove_trailing_close_tag = remove_trailing_close_tag;
  }

  // Brace styles
  if let Some(ref style) = config.control_brace_style {
    settings.control_brace_style = match style {
      crate::configuration::BraceStyle::SameLine => BraceStyle::SameLine,
      crate::configuration::BraceStyle::NextLine => BraceStyle::NextLine,
      crate::configuration::BraceStyle::AlwaysNextLine => BraceStyle::AlwaysNextLine,
    };
  }
  if let Some(v) = config.following_clause_on_newline {
    settings.following_clause_on_newline = v;
  }
  if let Some(ref style) = config.closure_brace_style {
    settings.closure_brace_style = match style {
      crate::configuration::BraceStyle::SameLine => BraceStyle::SameLine,
      crate::configuration::BraceStyle::NextLine => BraceStyle::NextLine,
      crate::configuration::BraceStyle::AlwaysNextLine => BraceStyle::AlwaysNextLine,
    };
  }
  if let Some(ref style) = config.function_brace_style {
    settings.function_brace_style = match style {
      crate::configuration::BraceStyle::SameLine => BraceStyle::SameLine,
      crate::configuration::BraceStyle::NextLine => BraceStyle::NextLine,
      crate::configuration::BraceStyle::AlwaysNextLine => BraceStyle::AlwaysNextLine,
    };
  }
  if let Some(ref style) = config.method_brace_style {
    settings.method_brace_style = match style {
      crate::configuration::BraceStyle::SameLine => BraceStyle::SameLine,
      crate::configuration::BraceStyle::NextLine => BraceStyle::NextLine,
      crate::configuration::BraceStyle::AlwaysNextLine => BraceStyle::AlwaysNextLine,
    };
  }
  if let Some(ref style) = config.classlike_brace_style {
    settings.classlike_brace_style = match style {
      crate::configuration::BraceStyle::SameLine => BraceStyle::SameLine,
      crate::configuration::BraceStyle::NextLine => BraceStyle::NextLine,
      crate::configuration::BraceStyle::AlwaysNextLine => BraceStyle::AlwaysNextLine,
    };
  }

  // Empty brace handling
  if let Some(v) = config.inline_empty_control_braces {
    settings.inline_empty_control_braces = v;
  }
  if let Some(v) = config.inline_empty_closure_braces {
    settings.inline_empty_closure_braces = v;
  }
  if let Some(v) = config.inline_empty_function_braces {
    settings.inline_empty_function_braces = v;
  }
  if let Some(v) = config.inline_empty_method_braces {
    settings.inline_empty_method_braces = v;
  }
  if let Some(v) = config.inline_empty_constructor_braces {
    settings.inline_empty_constructor_braces = v;
  }
  if let Some(v) = config.inline_empty_classlike_braces {
    settings.inline_empty_classlike_braces = v;
  }
  if let Some(v) = config.inline_empty_anonymous_class_braces {
    settings.inline_empty_anonymous_class_braces = v;
  }

  // Method chaining
  if let Some(ref style) = config.method_chain_breaking_style {
    settings.method_chain_breaking_style = match style {
      crate::configuration::MethodChainBreakingStyle::SameLine => MethodChainBreakingStyle::SameLine,
      crate::configuration::MethodChainBreakingStyle::NextLine => MethodChainBreakingStyle::NextLine,
    };
  }
  if let Some(v) = config.first_method_chain_on_new_line {
    settings.first_method_chain_on_new_line = v;
  }
  if let Some(v) = config.method_chain_semicolon_on_next_line {
    settings.method_chain_semicolon_on_next_line = v;
  }
  if let Some(v) = config.preserve_breaking_member_access_chain {
    settings.preserve_breaking_member_access_chain = v;
  }
  if let Some(v) = config.preserve_breaking_member_access_chain_first_method_on_same_line {
    settings.preserve_breaking_member_access_chain_first_method_on_same_line = v;
  }

  // Preservation flags
  if let Some(v) = config.preserve_breaking_argument_list {
    settings.preserve_breaking_argument_list = v;
  }
  if let Some(v) = config.inline_single_breaking_value_argument {
    settings.inline_single_breaking_value_argument = v;
  }
  if let Some(v) = config.preserve_breaking_array_like {
    settings.preserve_breaking_array_like = v;
  }
  if let Some(v) = config.preserve_breaking_parameter_list {
    settings.preserve_breaking_parameter_list = v;
  }
  if let Some(v) = config.preserve_breaking_attribute_list {
    settings.preserve_breaking_attribute_list = v;
  }
  if let Some(v) = config.preserve_breaking_conditional_expression {
    settings.preserve_breaking_conditional_expression = v;
  }
  if let Some(v) = config.preserve_breaking_condition_expression {
    settings.preserve_breaking_condition_expression = v;
  }
  if let Some(v) = config.preserve_breaking_binary_expression {
    settings.preserve_breaking_binary_expression = v;
  }
  if let Some(v) = config.preserve_breaking_pipe_expression {
    settings.preserve_breaking_pipe_expression = v;
  }

  // Operator and structural settings
  if let Some(v) = config.break_promoted_properties_list {
    settings.break_promoted_properties_list = v;
  }
  if let Some(v) = config.parameter_attribute_on_new_line {
    settings.parameter_attribute_on_new_line = v;
  }
  if let Some(v) = config.line_before_binary_operator {
    settings.line_before_binary_operator = v;
  }
  if let Some(v) = config.indent_binary_expression_continuation {
    settings.indent_binary_expression_continuation = v;
  }
  if let Some(v) = config.omit_redundant_arithmetic_binary_expression_parentheses {
    settings.omit_redundant_arithmetic_binary_expression_parentheses = v;
  }
  if let Some(v) = config.omit_redundant_bitwise_binary_expression_parentheses {
    settings.omit_redundant_bitwise_binary_expression_parentheses = v;
  }
  if let Some(v) = config.preserve_redundant_logical_binary_expression_parentheses {
    settings.preserve_redundant_logical_binary_expression_parentheses = v;
  }
  if let Some(v) = config.always_break_named_arguments_list {
    settings.always_break_named_arguments_list = v;
  }
  if let Some(v) = config.always_break_attribute_named_argument_lists {
    settings.always_break_attribute_named_argument_lists = v;
  }
  if let Some(v) = config.align_named_arguments {
    settings.align_named_arguments = v;
  }
  if let Some(v) = config.align_parameters {
    settings.align_parameters = v;
  }
  if let Some(v) = config.array_table_style_alignment {
    settings.array_table_style_alignment = v;
  }
  if let Some(v) = config.align_assignment_like {
    settings.align_assignment_like = v;
  }

  // Use statement organization
  if let Some(v) = config.sort_uses {
    settings.sort_uses = mago_formatter::settings::SortUses(map_sort_uses(v));
  }
  if let Some(v) = config.sort_class_methods {
    settings.sort_class_methods = v;
  }
  if let Some(v) = config.separate_use_types {
    settings.separate_use_types = v;
  }
  if let Some(v) = config.expand_use_groups {
    settings.expand_use_groups = v;
  }

  // Type hints and syntax
  if let Some(ref style) = config.null_type_hint {
    settings.null_type_hint = match style {
      crate::configuration::NullTypeHint::Question => NullTypeHint::Question,
      crate::configuration::NullTypeHint::NullPipe => NullTypeHint::NullPipe,
      crate::configuration::NullTypeHint::NullPipeLast => NullTypeHint::NullPipeLast,
    };
  }
  if let Some(v) = config.parentheses_around_new_in_member_access {
    settings.parentheses_around_new_in_member_access = v;
  }
  if let Some(v) = config.parentheses_around_assignment_operand {
    settings.parentheses_around_assignment_operand = v;
  }
  if let Some(v) = config.parentheses_in_new_expression {
    settings.parentheses_in_new_expression = v;
  }
  if let Some(v) = config.parentheses_in_exit_and_die {
    settings.parentheses_in_exit_and_die = v;
  }
  if let Some(v) = config.parentheses_in_attribute {
    settings.parentheses_in_attribute = v;
  }

  // Space control settings
  if let Some(v) = config.space_before_arrow_function_parameter_list_parenthesis {
    settings.space_before_arrow_function_parameter_list_parenthesis = v;
  }
  if let Some(v) = config.space_before_closure_parameter_list_parenthesis {
    settings.space_before_closure_parameter_list_parenthesis = v;
  }
  if let Some(v) = config.space_before_hook_parameter_list_parenthesis {
    settings.space_before_hook_parameter_list_parenthesis = v;
  }
  if let Some(v) = config.inline_abstract_property_hooks {
    settings.inline_abstract_property_hooks = v;
  }
  if let Some(v) = config.space_before_closure_use_clause_parenthesis {
    settings.space_before_closure_use_clause_parenthesis = v;
  }
  if let Some(v) = config.space_after_cast_unary_prefix_operators {
    settings.space_after_cast_unary_prefix_operators = v;
  }
  if let Some(v) = config.space_after_reference_unary_prefix_operator {
    settings.space_after_reference_unary_prefix_operator = v;
  }
  if let Some(v) = config.space_after_error_control_unary_prefix_operator {
    settings.space_after_error_control_unary_prefix_operator = v;
  }
  if let Some(v) = config.space_after_logical_not_unary_prefix_operator {
    settings.space_after_logical_not_unary_prefix_operator = v;
  }
  if let Some(v) = config.space_after_bitwise_not_unary_prefix_operator {
    settings.space_after_bitwise_not_unary_prefix_operator = v;
  }
  if let Some(v) = config.space_after_increment_unary_prefix_operator {
    settings.space_after_increment_unary_prefix_operator = v;
  }
  if let Some(v) = config.space_after_decrement_unary_prefix_operator {
    settings.space_after_decrement_unary_prefix_operator = v;
  }
  if let Some(v) = config.space_after_additive_unary_prefix_operator {
    settings.space_after_additive_unary_prefix_operator = v;
  }
  if let Some(v) = config.space_around_concatenation_binary_operator {
    settings.space_around_concatenation_binary_operator = v;
  }
  if let Some(v) = config.space_around_assignment_in_declare {
    settings.space_around_assignment_in_declare = v;
  }
  if let Some(v) = config.space_within_grouping_parenthesis {
    settings.space_within_grouping_parenthesis = v;
  }

  // Blank line configuration
  if let Some(v) = config.empty_line_after_control_structure {
    settings.empty_line_after_control_structure = v;
  }
  if let Some(v) = config.opening_tag_on_own_line {
    settings.opening_tag_on_own_line = v;
  }
  if let Some(v) = config.empty_line_after_opening_tag {
    settings.empty_line_after_opening_tag = v;
  }
  if let Some(v) = config.empty_line_after_declare {
    settings.empty_line_after_declare = v;
  }
  if let Some(v) = config.combine_opening_tag_and_declare {
    settings.combine_opening_tag_and_declare = v;
  }
  if let Some(v) = config.empty_line_after_namespace {
    settings.empty_line_after_namespace = v;
  }
  if let Some(v) = config.empty_line_after_use {
    settings.empty_line_after_use = v;
  }
  if let Some(v) = config.empty_line_after_symbols {
    settings.empty_line_after_symbols = v;
  }
  if let Some(v) = config.empty_line_between_same_symbols {
    settings.empty_line_between_same_symbols = v;
  }
  if let Some(v) = config.empty_line_after_class_like_constant {
    settings.empty_line_after_class_like_constant = v;
  }
  if let Some(v) = config.empty_line_after_class_like_open {
    settings.empty_line_after_class_like_open = v;
  }
  if let Some(v) = config.empty_line_before_class_like_close {
    settings.empty_line_before_class_like_close = v;
  }
  if let Some(v) = config.empty_line_after_enum_case {
    settings.empty_line_after_enum_case = v;
  }
  if let Some(v) = config.empty_line_after_trait_use {
    settings.empty_line_after_trait_use = v;
  }
  if let Some(v) = config.empty_line_after_property {
    settings.empty_line_after_property = v;
  }
  if let Some(v) = config.empty_line_after_method {
    settings.empty_line_after_method = v;
  }
  if let Some(v) = config.empty_line_before_return {
    settings.empty_line_before_return = v;
  }
  if let Some(v) = config.empty_line_before_dangling_comments {
    settings.empty_line_before_dangling_comments = v;
  }
  if let Some(v) = config.separate_class_like_members {
    settings.separate_class_like_members = v;
  }
  if let Some(ref order) = config.attributes_order {
    settings.attributes_order = map_sort_order(*order);
  }
  if let Some(v) = config.separate_attributes {
    settings.separate_attributes = v;
  }
  if let Some(v) = config.separate_trait_use {
    settings.separate_trait_use = v;
  }
  if let Some(v) = config.indent_heredoc {
    settings.indent_heredoc = v;
  }
  if let Some(v) = config.uppercase_literal_keyword {
    settings.uppercase_literal_keyword = v;
  }

  settings
}

fn map_sort_order(order: crate::configuration::SortOrder) -> SortOrder {
  match order {
    crate::configuration::SortOrder::Preserve => SortOrder::Preserve,
    crate::configuration::SortOrder::AlphanumericAscending => SortOrder::AlphanumericAscending,
    crate::configuration::SortOrder::AlphanumericDescending => SortOrder::AlphanumericDescending,
    crate::configuration::SortOrder::LengthAscending => SortOrder::LengthAscending,
    crate::configuration::SortOrder::LengthDescending => SortOrder::LengthDescending,
  }
}

fn map_sort_uses(sort_uses: crate::configuration::SortUses) -> SortOrder {
  match sort_uses {
    crate::configuration::SortUses::Preserve => SortOrder::Preserve,
    crate::configuration::SortUses::AlphanumericAscending => SortOrder::AlphanumericAscending,
    crate::configuration::SortUses::AlphanumericDescending => SortOrder::AlphanumericDescending,
    crate::configuration::SortUses::LengthAscending => SortOrder::LengthAscending,
    crate::configuration::SortUses::LengthDescending => SortOrder::LengthDescending,
  }
}

#[cfg(test)]
mod test {
  use super::*;

  #[test]
  fn formats_basic_php() {
    let input = "<?php\necho 'hello';\n";
    let config = crate::configuration::Configuration::default();
    let result = format_text(std::path::Path::new("test.php"), input, &config);
    assert!(result.is_ok());
  }

  #[test]
  fn returns_none_for_non_php() {
    let input = "const x = 1;";
    let config = crate::configuration::Configuration::default();
    let result = format_text(std::path::Path::new("test.js"), input, &config).unwrap();
    assert!(result.is_none());
  }

  #[test]
  fn schema_defaults_match_default_config() {
    use dprint_core::configuration::ConfigKeyMap;
    use dprint_core::configuration::GlobalConfiguration;

    let schema: serde_json::Value = serde_json::from_str(include_str!("../deployment/schema.json")).unwrap();
    let defaults = schema["properties"]
      .as_object()
      .unwrap()
      .iter()
      .map(|(name, property)| (name.clone(), property["default"].clone()))
      .collect::<serde_json::Map<_, _>>();
    let defaults: ConfigKeyMap = serde_json::from_value(serde_json::Value::Object(defaults)).unwrap();

    let global_config = GlobalConfiguration::default();
    let schema_result = crate::configuration::resolve_config(defaults, &global_config);
    assert!(
      schema_result.diagnostics.is_empty(),
      "{:?}",
      schema_result
        .diagnostics
        .iter()
        .map(|d| &d.property_name)
        .collect::<Vec<_>>()
    );
    let default_config = crate::configuration::resolve_config(ConfigKeyMap::new(), &global_config).config;

    let mut schema_settings = build_format_settings(&schema_result.config);
    let mut default_settings = build_format_settings(&default_config);
    // compare effective values since None falls back to trailing_comma in Mago
    schema_settings.trailing_comma_in_arguments = Some(
      schema_settings
        .trailing_comma_in_arguments
        .unwrap_or(schema_settings.trailing_comma),
    );
    default_settings.trailing_comma_in_arguments = Some(
      default_settings
        .trailing_comma_in_arguments
        .unwrap_or(default_settings.trailing_comma),
    );

    pretty_assertions::assert_eq!(schema_settings, default_settings);
    assert_eq!(
      build_php_version(&schema_result.config),
      build_php_version(&default_config)
    );
  }
}
