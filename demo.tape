# Records the demo for the README and the website, from demo mode: vhs demo.tape
# VHS writes only one GIF per tape, so the README shows the website's copy.

Output docs/demo.gif
Output docs/demo.mp4

Set Shell zsh
Set FontSize 26
Set Width 1500
Set Height 1340
Set Padding 24
Set Theme "Catppuccin Mocha"
Set TypingSpeed 60ms

# Start on the loaded list, so the first frame (and the website's poster) shows it.
Hide
Type "export PATH=$PWD/target/release:$PATH; clear" Enter
Type "gituppa --demo" Enter
Sleep 3s
Show

Sleep 1s
Screenshot docs/demo.png

Down@400ms 3
Sleep 1s

# Search narrows the list as you type; Enter keeps it, Esc brings everything back.
Type "/" Sleep 500ms
Type@250ms "api" Sleep 2s
Enter Sleep 1s
Down@400ms 2
Sleep 1s
Escape Sleep 2s

Type "r" Sleep 3s

Type "?" Sleep 3s
Escape Sleep 1s

Type "q" Sleep 500ms
