//! Resumable rg option scan. Values refer to the original argv until the caller drops Options.

use crate::cmd::{support, CmdCtx, CmdPoll};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::{KBytes, KVec};

// L16d 01 and 02. The listing itself is the only source of file type definitions.
pub const HELP: &str = "rg - recursively search for a pattern

Usage: rg [OPTIONS] PATTERN [PATH ...]

Description:
  rg (ripgrep) recursively searches directories for a regex pattern.
  Unlike grep, rg is recursive by default and respects .gitignore files.

  EXAMPLES:
    rg foo                    Search for 'foo' in current directory
    rg foo src/               Search in src/ directory
    rg -i foo                 Case-insensitive search
    rg -w foo                 Match whole words only
    rg -t js foo              Search only JavaScript files
    rg -g '*.ts' foo          Search files matching glob
    rg --hidden foo           Include hidden files
    rg -l foo                 List files with matches only

Options:
  -e, --regexp PATTERN    search for PATTERN (can be used multiple times)
  -f, --file FILE         read patterns from FILE, one per line
  -i, --ignore-case       case-insensitive search
  -s, --case-sensitive    case-sensitive search (overrides smart-case)
  -S, --smart-case        smart case (default: case-insensitive unless pattern has uppercase)
  -F, --fixed-strings     treat pattern as literal string
  -w, --word-regexp       match whole words only
  -x, --line-regexp       match whole lines only
  -v, --invert-match      select non-matching lines
  -r, --replace TEXT      replace matches with TEXT
  -c, --count             print count of matching lines per file
      --count-matches     print count of individual matches per file
  -l, --files-with-matches print only file names with matches
      --files-without-match print file names without matches
      --files             list files that would be searched
  -o, --only-matching     print only matching parts
  -m, --max-count NUM     stop after NUM matches per file
  -q, --quiet             suppress output, exit 0 on match
      --stats             print search statistics
  -n, --line-number       print line numbers (default: on)
  -N, --no-line-number    do not print line numbers
  -I, --no-filename       suppress the prefixing of file names
  -0, --null              use NUL as filename separator
  -b, --byte-offset       show byte offset of each match
      --column            show column number of first match
      --vimgrep           show results in vimgrep format
      --json              show results in JSON Lines format
  -A NUM                  print NUM lines after each match
  -B NUM                  print NUM lines before each match
  -C NUM                  print NUM lines before and after each match
      --context-separator SEP  separator for context groups (default: --)
  -U, --multiline         match patterns across lines
  -z, --search-zip        search in compressed files (gzip only)
  -g, --glob GLOB         include files matching GLOB
  -t, --type TYPE         only search files of TYPE (e.g., js, py, ts)
  -T, --type-not TYPE     exclude files of TYPE
  -L, --follow            follow symbolic links
  -u, --unrestricted      reduce filtering (-u: no ignore, -uu: +hidden, -uuu: +binary)
  -a, --text              search binary files as text
      --hidden            search hidden files and directories
      --no-ignore         don't respect .gitignore/.ignore files
  -d, --max-depth NUM     maximum search depth
      --sort TYPE         sort files (path, none)
      --heading           show file path above matches
      --passthru          print all lines (non-matches use - separator)
      --include-zero      include files with 0 matches in count output
      --type-list         list all available file types
      --help              display this help and exit
";
pub const TYPE_LIST: &str = "bat: *.bat, *.cmd
c: *.c, *.h
clojure: *.clj, *.cljc, *.cljs, *.edn
cpp: *.cpp, *.cc, *.cxx, *.hpp, *.hh, *.hxx, *.h
css: *.css, *.scss, *.sass, *.less
csv: *.csv, *.tsv
docker: Dockerfile, Dockerfile.*, *.dockerfile
go: *.go
graphql: *.graphql, *.gql
html: *.html, *.htm, *.xhtml
ini: *.ini, *.cfg, *.conf
java: *.java
js: *.js, *.mjs, *.cjs, *.jsx
json: *.json, *.jsonc, *.json5
kotlin: *.kt, *.kts
lua: *.lua
make: *.mk, *.mak, Makefile, GNUmakefile, makefile
markdown: *.md, *.mdx, *.markdown, *.mdown, *.mkd
md: *.md, *.mdx, *.markdown, *.mdown, *.mkd
perl: *.pl, *.pm, *.pod, *.t
php: *.php, *.phtml, *.php3, *.php4, *.php5
proto: *.proto
ps: *.ps1, *.psm1, *.psd1
py: *.py, *.pyi, *.pyw
rb: *.rb, *.rake, *.gemspec, Rakefile, Gemfile
rst: *.rst
rust: *.rs
scala: *.scala, *.sc
sh: *.sh, *.bash, *.zsh, *.fish, .bashrc, .zshrc, .profile
sql: *.sql
tex: *.tex, *.ltx, *.sty, *.cls
tf: *.tf, *.tfvars
toml: *.toml, Cargo.toml, pyproject.toml
ts: *.ts, *.tsx, *.mts, *.cts
txt: *.txt, *.text
xml: *.xml, *.xsl, *.xslt
yaml: *.yaml, *.yml
zig: *.zig
";
