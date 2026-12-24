# Records docs/compact.png, a still of the compact layout from demo mode: vhs compact.tape

# VHS always records; the GIF is a by-product, kept out of git.
Output target/compact.gif

Set Shell zsh
Set FontSize 24
Set Width 1800
Set Height 1000
Set Padding 24
Set Theme "Catppuccin Mocha"

Hide
Type "export PATH=$PWD/target/release:$PATH; clear" Enter
Type "gituppa --demo" Enter
Sleep 3s
Type "v"
Sleep 1s
Show

Sleep 500ms
Screenshot docs/compact.png
Type "q"
