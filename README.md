# folder-organizer
A simple folder organizer application made using Rust
This application was made with the help of Claude Code. 
It is a rather simple desktop application which sorts a messy folder into smaller folders by date (yyyy/mm), type (Documents, Images, Code, etc.) or both.

## How it works
- You can browse and select the folder which you want to sort. 
- It offers a preview stage in which you can see which folder each file will get sorted into.
- You have the option to undo any immediate changes that you make.

## Other features
- None of the files will get overwritten, any diplicate files will get saved with a different name.
- For example, if there are two files named photo.jpg, after sorting, they will get named as photo (1).jpg and photo (2).jpg
- It has editable rules on how to sort each file. We can edit organizer_rule.json to edit rules.

## Download
[Download the latest version](https://github.com/MickyMouse2/folder-organizer/releases/tag/v1.0.0)
- **Windows:** download the `.exe` and double-click it. If Windows shows a warning, click **More info**, then **Run anyway**.
- **Linux:** extract the `.tar.gz`, then run `./folder-organizer` in a terminal.
- **Mac:** build it from source with `cargo run --release`.
