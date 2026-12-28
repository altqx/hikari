pub(crate) const USAGE: &str = "\
hikarisub [options] [<file or folder>...]
hikarisub compile <in.hss> -o <out>
hikarisub convert <in.ass> [-o <out.hss>]
hikarisub mux <file.hss|file.ass> [-o <out.mkv>]

Opens the files, or a folder as a project, in HikariSub. A HikariSub that is already running opens them.

  -n, --new-window     Open them in a new window.
  -r, --reuse-window   Open them in the current window.
  --open-folder        Ask for a folder to open.
  --                   Everything after this is a file, also when it starts with -.
  -h, --help           Show this text.
  --version            Show the version.

Commands, without a window:
  compile              Make a subtitle file of a .hss. More: hikarisub compile --help
  convert              Convert an .ass file to .hss. More: hikarisub convert --help
  mux                  Put subtitles and fonts into an .mkv. More: hikarisub mux --help

For plugins and agents, without a window:
  --test-plugin <folder> <tests.jsonl> [--document <file>] [--timeout <ms>] [--json]
                       Run the tests of a plugin.
  --export-docs <folder>
                       Write the reference of the HikariSub API.
  --mcp [--mcp-profile <progressive|code-mode|full>] [--mcp-groups <groups>]
                       Connect an AI agent to the running HikariSub over stdin and stdout.";
