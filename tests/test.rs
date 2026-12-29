extern crate dprint_development;
extern crate dprint_plugin_mago;

use std::path::PathBuf;
use std::sync::Arc;

use dprint_core::configuration::*;
use dprint_development::*;
use dprint_plugin_mago::configuration::Configuration;
use dprint_plugin_mago::configuration::resolve_config;
use dprint_plugin_mago::*;

#[test]
fn test_specs() {
  let global_config = GlobalConfiguration::default();

  run_specs(
    &PathBuf::from("./tests/specs"),
    &ParseSpecOptions {
      default_file_name: "file.php",
    },
    &RunSpecsOptions {
      fix_failures: std::env::var("FIX").is_ok(),
      format_twice: true,
    },
    {
      let global_config = global_config.clone();
      Arc::new(move |file_path, file_text, range, spec_config| {
        let spec_config: ConfigKeyMap = serde_json::from_value(spec_config.clone().into()).unwrap();
        let config_result = resolve_config(spec_config, &global_config);
        ensure_no_diagnostics(&config_result.diagnostics);

        let result = match range {
          Some(range) => format_text_range(file_path, file_text, range, &config_result.config),
          None => format_text(file_path, file_text, &config_result.config),
        };
        Ok(result?)
      })
    },
    Arc::new(move |_file_path, _file_text, _spec_config| panic!("Plugin does not support dprint-core tracing.")),
  )
}

#[test]
fn should_fail_on_parse_error_php() {
  let config = Configuration::default();
  let err = format_text(&PathBuf::from("./file.php"), "<?php\nfunction test( {}", &config).unwrap_err();
  assert!(!err.to_string().is_empty());
}

#[test]
fn should_format_basic_php() {
  let config = Configuration::default();
  let result = format_text(&PathBuf::from("./file.php"), "<?php\necho   'hello'  ;", &config).unwrap();
  assert!(result.is_some());
}

#[test]
fn should_return_none_for_non_php_files() {
  let config = Configuration::default();
  let result = format_text(&PathBuf::from("./file.js"), "const x = 1;", &config).unwrap();
  assert!(result.is_none());
}

#[test]
fn should_keep_line_endings_with_global_new_line_kind_auto() {
  let config = resolve_with_global_new_line_kind(ConfigKeyMap::new(), NewLineKind::Auto);
  // it isn't an option, so it isn't in the resolved config dprint shows
  let resolved_config = serde_json::to_value(&config).unwrap();
  assert!(resolved_config.get("keepLineEndings").is_none());
  let file_path = PathBuf::from("./file.php");
  let result = format_text(&file_path, "<?php\r\n\r\n$a   =   1;\r\n", &config).unwrap();
  assert_eq!(result.unwrap(), "<?php\r\n\r\n$a = 1;\r\n");
  let result = format_text(&file_path, "<?php\r\n\r\n$a = 1;\r\n", &config).unwrap();
  assert!(result.is_none());
  let result = format_text(&file_path, "<?php\n\n$a   =   1;\n", &config).unwrap();
  assert_eq!(result.unwrap(), "<?php\n\n$a = 1;\n");

  // the line breaks a range adds are the file's too
  let text = "<?php\r\n\r\nclass A\r\n{\r\n    public function   b( $x ){return $x;}\r\n}\r\n";
  let start = text.find("b( $x )").unwrap();
  let result = format_text_range(&file_path, text, start..start + 7, &config).unwrap();
  assert_eq!(
    result.unwrap(),
    "<?php\r\n\r\nclass A\r\n{\r\n    public function b($x)\r\n    {\r\n        return $x;\r\n    }\r\n}\r\n"
  );
}

#[test]
fn should_prefer_end_of_line_over_global_new_line_kind_auto() {
  let mut config = ConfigKeyMap::new();
  config.insert("endOfLine".to_string(), ConfigKeyValue::from_str("auto"));
  let config = resolve_with_global_new_line_kind(config, NewLineKind::Auto);
  // Mago's `auto` is a line feed
  let result = format_text(&PathBuf::from("./file.php"), "<?php\r\n\r\n$a = 1;\r\n", &config).unwrap();
  assert_eq!(result.unwrap(), "<?php\n\n$a = 1;\n");
}

#[test]
fn should_format_range_in_statement() {
  let text = "<?php\n\n$a=1;\n$b   =   2;\n$c=3;\n";
  let start = text.find("=   2").unwrap();
  let result = format_php_range(text, start..start + 1);
  assert_eq!(result.unwrap(), "<?php\n\n$a=1;\n$b = 2;\n$c=3;\n");
}

#[test]
fn should_format_range_in_class_member() {
  let text =
    "<?php\n\nclass A\n{\n    public function a(){return 1;}\n\n    public function   b( $x ){return $x;}\n}\n";
  // in the method's signature, so the whole method is the smallest enclosing member
  let start = text.find("b( $x )").unwrap();
  let result = format_php_range(text, start..start + 7);
  assert_eq!(
    result.unwrap(),
    "<?php\n\nclass A\n{\n    public function a(){return 1;}\n\n    public function b($x)\n    {\n        return $x;\n    }\n}\n"
  );
}

#[test]
fn should_return_none_for_formatted_range() {
  let text = "<?php\n\n$a=1;\n$b = 2;\n$c=3;\n";
  let start = text.find("$b").unwrap();
  let result = format_php_range(text, start..start + 7);
  assert!(result.is_none());
}

#[test]
fn should_format_range_after_multi_byte_chars() {
  let text = "<?php\n\n$a='héllo 😀';\n$b   =   'wörld';\n$c=3;\n";
  let start = text.find("$b").unwrap();
  let end = text.find("$c").unwrap();
  let result = format_php_range(text, start..end);
  assert_eq!(result.unwrap(), "<?php\n\n$a='héllo 😀';\n$b = 'wörld';\n$c=3;\n");
}

#[test]
fn should_return_none_for_range_in_non_php_files() {
  let result = format_text_range(
    &PathBuf::from("./file.js"),
    "const x=1;",
    0..10,
    &Configuration::default(),
  )
  .unwrap();
  assert!(result.is_none());
}

#[test]
fn should_inherit_trailing_comma_in_arguments_from_trailing_comma() {
  let mut config = ConfigKeyMap::new();
  config.insert("trailingComma".to_string(), ConfigKeyValue::Bool(false));
  config.insert("preserveBreakingArgumentList".to_string(), ConfigKeyValue::Bool(true));
  let result = resolve_config(config, &GlobalConfiguration::default());
  ensure_no_diagnostics(&result.diagnostics);
  assert_eq!(result.config.trailing_comma_in_arguments, Some(false));

  let formatted = format_text(
    &PathBuf::from("./file.php"),
    "<?php\n\nfoo(\n    'a',\n    'b',\n);\n",
    &result.config,
  )
  .unwrap();
  assert_eq!(formatted.unwrap(), "<?php\n\nfoo(\n    'a',\n    'b'\n);\n");
}

fn format_php_range(text: &str, range: std::ops::Range<usize>) -> Option<String> {
  format_text_range(&PathBuf::from("./file.php"), text, range, &Configuration::default()).unwrap()
}

fn resolve_with_global_new_line_kind(config: ConfigKeyMap, new_line_kind: NewLineKind) -> Configuration {
  let global_config = GlobalConfiguration {
    new_line_kind: Some(new_line_kind),
    ..Default::default()
  };
  let result = resolve_config(config, &global_config);
  ensure_no_diagnostics(&result.diagnostics);
  result.config
}
