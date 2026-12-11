Wrapper plugin that formats PHP code via [Mago](https://github.com/carthage-software/mago).

Formats .php files.

## Install and setup

In your project's directory with a dprint.json file, run:

```shellsession
dprint add mago
```

This will update your config file to have an entry for the plugin. Then optionally specify a `"mago"` property to add configuration:

```jsonc
{
  "mago": {
    // mago's config goes here
  },
  "plugins": [
    "npm:@dprint/mago@x.x.x"
  ]
}
```
