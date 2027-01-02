#!/bin/sh
# Links as somebody else could put them into a shared folder: links.sh <top of the server> <name of the server>...
# Every server has its own, because they are all tested at the same time, and another set for the test of the whole app.
set -e
cd "$1"
shift
for server in "$@"; do
  for name in "$server" "$server with the app"; do
    top="Links of $name"
    mkdir -p "$top/Other/Deep" "$top/Empty"
    echo stays >"Stays of $name.txt"
    echo stays >"$top/Other/File.txt"
    echo stays >"$top/Other/Deep/File.txt"
    link() {
      mkdir -p "$top/$1/Real/Deep"
      echo mine. >"$top/$1/Own.txt"
      echo mine. >"$top/$1/Real/Deep/File.txt"
      ln -s "$2" "$top/$1/$3"
    }
    link "To a folder" ../Other Inside
    link "To an empty folder" ../Empty Inside
    link "To a file" ../Other/File.txt Inside.txt
    link "To the folder above" .. Inside
    link "To the top" ../.. Inside
    link "To itself" . Inside
    link "To its neighbour" Real Inside
    link "To its neighbour, before" Real A
    link "To nowhere" Nothing Inside
    ln -s Other "$top/Link to a folder"
    ln -s Empty "$top/Link to an empty folder"
    ln -s Other/File.txt "$top/Link to a file.txt"
  done
  # Windows does not allow such names, so Samba shows other ones. None of them is a link.
  top="Names of $server"
  mkdir -p "$top/Folder/12:30/Why: this" "$top/12:30"
  for file in "aux.c" "Really?.txt" "Folder/Plan.txt" "Folder/What?.txt" "Folder/12:30/aux.c" "Folder/12:30/Why: this/File.txt" "12:30/File.txt"; do
    echo mine. >"$top/$file"
  done
done
