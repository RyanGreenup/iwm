-- Project-local lazy.nvim spec (lazy.nvim's `local_spec`): Neovim asks to trust
-- this file the first time it is loaded from this repo.
--
-- Analyse the workspace as macOS, so code behind `cfg(target_os = "macos")`
-- (crates/unsafe_macos_desktop and its objc2 dependencies) resolves on a Linux
-- host instead of being greyed out.
--
-- It has to be a client setting. rust-analyzer loads the whole cargo workspace
-- with one target, and in testing it ignored `cargo.target` from a
-- rust-analyzer.toml and CARGO_BUILD_TARGET in its environment. Checking needs
-- only the rustup target (`just init`), not the macOS SDK.
return {
  {
    "mrcjkb/rustaceanvim",
    -- Runs after the global opts function, so it only adds the target.
    opts = function(_, opts)
      opts.server = opts.server or {}
      opts.server.default_settings = vim.tbl_deep_extend("force", opts.server.default_settings or {}, {
        ["rust-analyzer"] = { cargo = { target = "aarch64-apple-darwin" } },
      })
    end,
  },
}
