-- Read and write the Obsidian vault from Neovim (obsidian.nvim). Returns a
-- lazy.nvim plugin spec; config/lazy.lua puts it in the list.
--
-- The settings follow what the Obsidian app does in this vault (see its
-- .obsidian/*.json and CLAUDE.md), so a note made here looks like one made
-- there: daily notes in daily/, new notes in notes/ under their title, links
-- as [[name]], and no frontmatter added on its own.

-- The vault is at a different place on each system.
local function find_vault()
  for _, dir in ipairs({
    "/mnt/d/Obsidian", -- WSL
    "D:/Obsidian", -- Windows
    vim.fn.expand("~/obsidian"), -- macOS
  }) do
    if vim.fn.isdirectory(dir .. "/.obsidian") == 1 then
      return dir
    end
  end
end

local vault = find_vault()

-- The vault's templates are written for the Templater plugin (<% ... %>),
-- which obsidian.nvim does not read. Copy them to the cache directory with
-- the expressions they use turned into obsidian.nvim's {{...}}, and use the
-- copies. An expression that is not known here is copied as it is.
local function translate_templates(from, to)
  vim.fn.mkdir(to, "p")
  for name, kind in vim.fs.dir(from) do
    if kind == "file" and name:match("%.md$") then
      local file = assert(io.open(from .. "/" .. name, "rb"))
      local text = file:read("a")
      file:close()
      text = text
        -- a day N days from the date in the note's name (daily notes)
        :gsub('<%%%s*tp%.date%.now%("YYYY%-MM%-DD",%s*(%-?%d+),%s*tp%.file%.title,%s*"YYYY%-MM%-DD"%)%s*%%>', "{{daily:%1}}")
        -- today, in the given format
        :gsub('<%%%s*tp%.date%.now%("([^"]*)"%)%s*%%>', "{{date:%1}}")
      file = assert(io.open(to .. "/" .. name, "wb"))
      file:write(text)
      file:close()
    end
  end
end

return {
  "obsidian-nvim/obsidian.nvim",
  version = "*", -- the latest release, not the latest commit
  cond = vault ~= nil, -- only on a system that has the vault
  -- The plugin uses a picker only if it finds it loaded, so load fzf-lua
  -- with it instead of on its first command.
  dependencies = { "ibhagwan/fzf-lua" },
  ft = "markdown",
  cmd = "Obsidian",
  keys = {
    { "<Leader>oo", "<Cmd>Obsidian quick_switch<CR>", desc = "Obsidian: open a note" },
    { "<Leader>o/", "<Cmd>Obsidian search<CR>", desc = "Obsidian: search in notes" },
    { "<Leader>ot", "<Cmd>Obsidian today<CR>", desc = "Obsidian: today's daily note" },
    { "<Leader>od", "<Cmd>Obsidian dailies<CR>", desc = "Obsidian: daily notes" },
    { "<Leader>on", "<Cmd>Obsidian new<CR>", desc = "Obsidian: new note" },
    { "<Leader>ob", "<Cmd>Obsidian backlinks<CR>", desc = "Obsidian: backlinks of this note" },
  },
  init = function()
    -- The plugin's own mappings take <C-a> and <C-x> in a note, which
    -- dial.nvim has. Leave them out and set the rest below.
    vim.g.obsidian_default_keymap = false
  end,
  opts = function()
    local templates = vim.fn.stdpath("cache") .. "/obsidian-templates"
    translate_templates(vault .. "/config/templates", templates)

    return {
      legacy_commands = false, -- only :Obsidian, not the old :ObsidianXxx
      workspaces = { { name = "vault", path = vault } },
      picker = { name = "fzf-lua" },

      -- A new note is notes/<title>.md, the title as it was typed (the vault
      -- names a note after its concept, mostly in Japanese). Only what a
      -- file name cannot hold on Windows is taken out.
      notes_subdir = "notes",
      new_notes_location = "notes_subdir",
      note_id_func = function(title)
        local name = vim.trim((title or ""):gsub('[\\/:*?"<>|]', ""))
        return name ~= "" and name or os.date("%Y%m%d%H%M%S")
      end,

      -- Most notes have no frontmatter, and the ones that do have the
      -- vault's own keys (type, status, created). Never add or rewrite it.
      frontmatter = { enabled = false },

      daily_notes = {
        folder = "daily",
        date_format = "YYYY-MM-DD",
        template = "daily.md",
        workdays_only = false, -- "yesterday" is yesterday, also on a Monday
      },
      templates = {
        folder = templates,
        substitutions = {
          -- {{daily:N}}: the day N days from the one the note is named after
          daily = function(ctx, days)
            local note = ctx.partial_note
            local y, m, d = tostring(note and note.id or ""):match("^(%d+)-(%d+)-(%d+)$")
            local day = y and os.time({ year = y, month = m, day = d, hour = 12 }) or os.time()
            return os.date("%Y-%m-%d", day + (tonumber(days) or 0) * 86400)
          end,
        },
      },
      attachments = { folder = "attachment" },

      -- Keep an index of the notes (names, aliases, headings) under
      -- stdpath("cache"), checked against the files at startup. Without it
      -- every [[ completion runs rg over the vault, which takes seconds on
      -- WSL, where the vault is on a Windows drive.
      cache = { enabled = true },

      -- No concealed characters or icons drawn over the text: the buffer
      -- shows the file as it is (tree-sitter still highlights it).
      ui = { enable = false },

      callbacks = {
        post_setup = function()
          -- The plugin asks which workspace a path is in for every note it
          -- lists (once per candidate of a [[ completion), and resolves
          -- symlinks each time to answer. On WSL that is a round trip to
          -- Windows per note: 6 seconds for 1100 notes. A path that is
          -- already written under the vault needs no resolving (the vault
          -- holds no symlinks); anything else goes the plugin's own way.
          local api = require("obsidian.api")
          local find_workspace = api.find_workspace
          api.find_workspace = function(path)
            local name = vim.fs.normalize(tostring(path))
            if not name:find("/..", 1, true) then
              for _, workspace in ipairs(Obsidian.workspaces or {}) do
                local root = vim.fs.normalize(tostring(workspace.root))
                if root == vim.fs.normalize(vault) and vim.startswith(name, root .. "/") then
                  return workspace
                end
              end
            end
            return find_workspace(path)
          end
        end,
        enter_note = function()
          local actions = require("obsidian.actions")
          local map = function(lhs, rhs, desc, opts)
            vim.keymap.set("n", lhs, rhs, vim.tbl_extend("force", { buffer = true, desc = desc }, opts or {}))
          end
          -- follow the link under the cursor, toggle a checkbox, fold a heading
          map("<CR>", actions.smart_action, "Obsidian: smart action", { expr = true })
          map("]o", function() actions.nav_link("next") end, "Obsidian: next link")
          map("[o", function() actions.nav_link("prev") end, "Obsidian: previous link")
        end,
      },
    }
  end,
}
