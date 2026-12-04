use super::configuration::Configuration;
use super::configuration::resolve_config;

use dprint_core::configuration::ConfigKeyMap;
use dprint_core::configuration::GlobalConfiguration;
use dprint_core::generate_plugin_code;
use dprint_core::plugins::CheckConfigUpdatesMessage;
use dprint_core::plugins::ConfigChange;
use dprint_core::plugins::FileEncoding;
use dprint_core::plugins::FileMatchingInfo;
use dprint_core::plugins::FormatError as CoreFormatError;
use dprint_core::plugins::FormatResult;
use dprint_core::plugins::PluginInfo;
use dprint_core::plugins::PluginResolveConfigurationResult;
use dprint_core::plugins::SyncFormatRequest;
use dprint_core::plugins::SyncHostFormatRequest;
use dprint_core::plugins::SyncPluginHandler;
use dprint_core::plugins::decode_file_bytes;

struct MagoPluginHandler;

impl SyncPluginHandler<Configuration> for MagoPluginHandler {
  fn resolve_config(
    &mut self,
    config: ConfigKeyMap,
    global_config: &GlobalConfiguration,
  ) -> PluginResolveConfigurationResult<Configuration> {
    let result = resolve_config(config, global_config);
    let file_extensions = vec!["php".to_string()];
    PluginResolveConfigurationResult {
      config: result.config,
      diagnostics: result.diagnostics,
      file_matching: FileMatchingInfo {
        file_extensions,
        file_names: vec![],
        additive: false,
      },
    }
  }

  fn check_config_updates(&self, _message: CheckConfigUpdatesMessage) -> Result<Vec<ConfigChange>, CoreFormatError> {
    Ok(Vec::new())
  }

  fn plugin_info(&mut self) -> PluginInfo {
    let version = env!("CARGO_PKG_VERSION").to_string();
    PluginInfo {
      name: env!("CARGO_PKG_NAME").to_string(),
      version: version.clone(),
      config_key: "mago".to_string(),
      help_url: "https://dprint.dev/plugins/mago".to_string(),
      config_schema_url: format!(
        "https://plugins.dprint.dev/dprint/dprint-plugin-mago/{}/schema.json",
        version
      ),
      update_url: Some("https://plugins.dprint.dev/dprint/dprint-plugin-mago/latest.json".to_string()),
      supports_range_formatting: true,
      skip_stable_format: false,
    }
  }

  fn license_text(&mut self) -> String {
    std::str::from_utf8(include_bytes!("../LICENSE")).unwrap().into()
  }

  fn format(
    &mut self,
    request: SyncFormatRequest<Configuration>,
    _format_with_host: impl FnMut(SyncHostFormatRequest) -> FormatResult,
  ) -> FormatResult {
    let (text, encoding) = decode_file_bytes(request.file_bytes)?;
    // the range is in byte offsets of the file, so adjust it to offsets in the decoded text
    let range = match encoding {
      FileEncoding::Utf8 => request.range,
      FileEncoding::Utf8Bom => request
        .range
        .map(|range| range.start.saturating_sub(3)..range.end.saturating_sub(3)),
      // the offsets don't map to the decoded text, so format the whole file
      FileEncoding::Utf16Le | FileEncoding::Utf16Be => None,
    };
    let maybe_text = match range {
      Some(range) => super::format_text_range(request.file_path, &text, range, request.config),
      None => super::format_text(request.file_path, &text, request.config),
    }
    .map_err(CoreFormatError::new)?;
    Ok(maybe_text.map(|t| encoding.encode(t)))
  }
}

generate_plugin_code!(MagoPluginHandler, MagoPluginHandler);
