# Changelog

What changes for people who use feedme. Each [release](https://github.com/Cluxnei/feedme/releases) has the
binaries, the image's digest and every pull request.

## [2.4.2](https://github.com/Cluxnei/feedme/compare/v2.4.1...v2.4.2) (2027-01-01)


### Fixed

* Updated the library that cleans HTML. ([27ff158](https://github.com/Cluxnei/feedme/commit/27ff158184aceea1a8b7685d69833771b7b2b5284775f824d84a430448a4c177))

## [2.4.1](https://github.com/Cluxnei/feedme/compare/v2.4.0...v2.4.1) (2026-12-30)


### Fixed

* After moving around a canvas, the frames that come into view no longer stay blank for up to three seconds while waiting for those left behind. ([daf080e](https://github.com/Cluxnei/feedme/commit/daf080e76a8d300d0038e6c33845aad7d09815490750daedf40e7a394d658d91))

## [2.4.0](https://github.com/Cluxnei/feedme/compare/v2.3.0...v2.4.0) (2026-12-30)


### New

* `GET /cards/{card}/mentions` says which comment on a frame mentions the card, as `comment_id`. ([eff6ba6](https://github.com/Cluxnei/feedme/commit/eff6ba6a34934b4b12f520a8ee9bdf11d31a13cdb0bc7efdd14330b222980083))
* A comment on a frame has a `number`, the one on its pin, in the API, in `read_canvas` and in `feedme frame comments`, so that "fix comment 3" means something to an agent. ([eff6ba6](https://github.com/Cluxnei/feedme/commit/eff6ba6a34934b4b12f520a8ee9bdf11d31a13cdb0bc7efdd14330b222980083))
* Canvases have pages in the web UI: the frames that agents publish run side by side on a surface that you pan and zoom, and each has its history. Members move and resize them, and a click makes one usable. ([6753813](https://github.com/Cluxnei/feedme/commit/675381354451d142582b806f4284f45d680acd287845fe2a87001bdfd9fd3e26))
* Canvases, for agents. On a canvas an agent publishes frames, live pages in HTML or SVG side by side, with versions, a place and a size; comments point at a spot of a frame, are answered and resolved, and a frame can be linked to cards. In the API, on the command line (`feedme canvas`, `feedme frame`) and in MCP (`read_canvas`, `publish_frame`, `comment_on_frame`, `organize_canvas`). ([bf137ed](https://github.com/Cluxnei/feedme/commit/bf137ed38ff0afd1df916929dfb71b561fb73a1c857a239a9b5e57b63ae29f1f))
* People comment on a point of a canvas's frame in the web UI. Open comments are numbered pins over the frame, answered, resolved and edited beside it, and what agents answer shows as it comes. Each comment has a page of its own, where the activity and the search lead. ([eff6ba6](https://github.com/Cluxnei/feedme/commit/eff6ba6a34934b4b12f520a8ee9bdf11d31a13cdb0bc7efdd14330b222980083))
* the canvas is translated in all of the web UI's languages ([c3a9e6d](https://github.com/Cluxnei/feedme/commit/c3a9e6d55f1a2294c8501aace5d4d2ef4d4c3026c8974bb763e43adfc98d7fa0))
* The search finds frames by their title, by what can be read on them, and by their comments. ([bf137ed](https://github.com/Cluxnei/feedme/commit/bf137ed38ff0afd1df916929dfb71b561fb73a1c857a239a9b5e57b63ae29f1f))


### Fixed

* the button of the search stays on one line in Japanese, Chinese and Korean ([c3a9e6d](https://github.com/Cluxnei/feedme/commit/c3a9e6d55f1a2294c8501aace5d4d2ef4d4c3026c8974bb763e43adfc98d7fa0))
* the rule of a card's prefix says that digits are allowed ([c3a9e6d](https://github.com/Cluxnei/feedme/commit/c3a9e6d55f1a2294c8501aace5d4d2ef4d4c3026c8974bb763e43adfc98d7fa0))

## [2.3.0](https://github.com/Cluxnei/feedme/compare/v2.2.0...v2.3.0) (2026-12-28)


### New

* `--project` and `FEEDME_PROJECT` say on the command line which project is meant ([d3dba67](https://github.com/Cluxnei/feedme/commit/d3dba67dc1be8d2d046e93bcd37442b841ca978872b10ecc1a04728517ddeade))
* a board can be moved to another project with its cards, a card to a board of another project, and a page with all that is under it. Keys, addresses, links and history stay ([d3dba67](https://github.com/Cluxnei/feedme/commit/d3dba67dc1be8d2d046e93bcd37442b841ca978872b10ecc1a04728517ddeade))
* A page of the wiki takes more of a wide screen, and the scrollbars of the tree, tables and code are thin and unobtrusive. ([2b313ac](https://github.com/Cluxnei/feedme/commit/2b313ac0489a0da2008b5bb39902dcfa33faa4804dabcdcfbe3d488b2348bb3a))
* a page where a workspace's admins create, rename, archive and restore projects, and change their address and prefix. A board moves to another project in its settings ([4918141](https://github.com/Cluxnei/feedme/commit/4918141509f8a1240f01e99866bf5629fe5b2183cec0bd0616250c689b87f528))
* a workspace can have several projects, each with its boards, its wiki and the prefix of its cards' keys, through the API, MCP and the command line. Whoever upgrades has nothing to do: what a workspace has becomes its first project, with the same keys, addresses and history, and everything goes on as before until somebody creates a second one. 2.2.0 and before do not open the files of the workspaces after this upgrade; the copies from before it are in `data/undo/` ([d3dba67](https://github.com/Cluxnei/feedme/commit/d3dba67dc1be8d2d046e93bcd37442b841ca978872b10ecc1a04728517ddeade))
* Each workspace has an Analytics page with who did what, people and agents alike: cards created and finished, pages created and edited, and comments, over 7, 30 or 90 days or all time. It counts what was done before this version too. Older versions of feedme do not open a workspace's file after this upgrade, so take a backup first. ([49ee5c5](https://github.com/Cluxnei/feedme/commit/49ee5c5db0adb244b977408e4a29bce0b95b876d766070f1205f22a1503a786e))
* in the web UI, a workspace with several projects says in the bar which one you are in, and changes it in one click, from board to board and from wiki to wiki. Activity and search name the project of each thing, and can show one project alone. Old addresses go on working, and nothing changes where there is one project ([4918141](https://github.com/Cluxnei/feedme/commit/4918141509f8a1240f01e99866bf5629fe5b2183cec0bd0616250c689b87f528))
* projects and analytics are translated in all of the web UI's languages ([#157](https://github.com/Cluxnei/feedme/issues/157)) ([a8837f5](https://github.com/Cluxnei/feedme/commit/a8837f50b546a551dd1d1f88c089bfa688666498b1711fe46719ae119725b312))
* the instructions that connect an agent say so when the workspace has several projects, and that the agent has to say which one it means ([4918141](https://github.com/Cluxnei/feedme/commit/4918141509f8a1240f01e99866bf5629fe5b2183cec0bd0616250c689b87f528))
* The wiki opens on the first page of its tree. Recent changes has a place of its own, after the tree with Loose pages. ([2b313ac](https://github.com/Cluxnei/feedme/commit/2b313ac0489a0da2008b5bb39902dcfa33faa4804dabcdcfbe3d488b2348bb3a))


### Fixed

* an archived board can no longer be renamed by moving it to the project it is already in ([4918141](https://github.com/Cluxnei/feedme/commit/4918141509f8a1240f01e99866bf5629fe5b2183cec0bd0616250c689b87f528))

## [2.2.0](https://github.com/Cluxnei/feedme/compare/v2.1.0...v2.2.0) (2026-12-25)


### New

* A card's page has its text and comments on one side, and its column, claim, priority, labels, dates, blockers and pages on the other. ([9f81a35](https://github.com/Cluxnei/feedme/commit/9f81a3514c87ab52b9629edfa014e7a9d79dd6f973d2944677cb10b518993d50))
* Activity is grouped by day, and shows columns and labels in their colours. ([1d4299d](https://github.com/Cluxnei/feedme/commit/1d4299d25e5fc844db879d4a770d118be9930b3fd21bd3e58c3030f6edb74f91))
* Login, agents, board settings and the administration have the new look. ([d1cf85c](https://github.com/Cluxnei/feedme/commit/d1cf85c58dcb59cb7dd107396e44e668779672baf5805db2c199af7c44086d2e))
* Long code that is shown whole can be folded again from anywhere in it. ([1d4299d](https://github.com/Cluxnei/feedme/commit/1d4299d25e5fc844db879d4a770d118be9930b3fd21bd3e58c3030f6edb74f91))
* Search has a large field, looks for cards, pages or files alone, shows the key and the column of a card and whether a comment was what matched, and marks the words in titles too. ([1d4299d](https://github.com/Cluxnei/feedme/commit/1d4299d25e5fc844db879d4a770d118be9930b3fd21bd3e58c3030f6edb74f91))
* The administration's overview has each measure as a large figure with its chart. ([d1cf85c](https://github.com/Cluxnei/feedme/commit/d1cf85c58dcb59cb7dd107396e44e668779672baf5805db2c199af7c44086d2e))
* The agents page shows who is at work now, on which cards and since when, and follows it live. Tokens are a list of their own. ([d1cf85c](https://github.com/Cluxnei/feedme/commit/d1cf85c58dcb59cb7dd107396e44e668779672baf5805db2c199af7c44086d2e))
* The new screens of the board, cards, wiki, search and agents are now translated in all of the web UI's languages. ([8ef08c1](https://github.com/Cluxnei/feedme/commit/8ef08c175c8d03837e35e5d35fd9260553747a20f963c33bc1b85b1308b1d472))
* The web UI has a new look: a bar in the brand's orange with a search field, a board with coloured columns that scroll by themselves, labels in colours, priorities as icons, and a card that somebody works on in plain sight. ([9f81a35](https://github.com/Cluxnei/feedme/commit/9f81a3514c87ab52b9629edfa014e7a9d79dd6f973d2944677cb10b518993d50))
* The wiki has a new look: the text on a sheet with larger type, the tree of pages in a panel that always shows the open page, and beside the text who changed it, its versions, its cards and its sections. ([1d4299d](https://github.com/Cluxnei/feedme/commit/1d4299d25e5fc844db879d4a770d118be9930b3fd21bd3e58c3030f6edb74f91))


### Fixed

* "Skip to content" on a page of the wiki goes past the tree of pages. ([1d4299d](https://github.com/Cluxnei/feedme/commit/1d4299d25e5fc844db879d4a770d118be9930b3fd21bd3e58c3030f6edb74f91))
* A column's name of one long word is no longer written over the next column. ([9f81a35](https://github.com/Cluxnei/feedme/commit/9f81a3514c87ab52b9629edfa014e7a9d79dd6f973d2944677cb10b518993d50))
* A live update no longer takes the focus of the keyboard from a Copy button or from the link to a card's column. ([9f81a35](https://github.com/Cluxnei/feedme/commit/9f81a3514c87ab52b9629edfa014e7a9d79dd6f973d2944677cb10b518993d50))
* A refusal is shown right under the field that it is about. ([d1cf85c](https://github.com/Cluxnei/feedme/commit/d1cf85c58dcb59cb7dd107396e44e668779672baf5805db2c199af7c44086d2e))
* Each Rename and Restore button says which board or column it is for to a screen reader, and names in Arabic or Hebrew are typed in their own direction. ([d1cf85c](https://github.com/Cluxnei/feedme/commit/d1cf85c58dcb59cb7dd107396e44e668779672baf5805db2c199af7c44086d2e))
* Opening long code with the keyboard no longer leaves the focus far off the screen. ([1d4299d](https://github.com/Cluxnei/feedme/commit/1d4299d25e5fc844db879d4a770d118be9930b3fd21bd3e58c3030f6edb74f91))
* Renaming, creating, archiving or restoring a board leaves the keyboard's focus on what says so, and not at the top of the page. ([d1cf85c](https://github.com/Cluxnei/feedme/commit/d1cf85c58dcb59cb7dd107396e44e668779672baf5805db2c199af7c44086d2e))
* The tab of the open board is always in sight, however many boards there are. ([9f81a35](https://github.com/Cluxnei/feedme/commit/9f81a3514c87ab52b9629edfa014e7a9d79dd6f973d2944677cb10b518993d50))

## [2.1.0](https://github.com/Cluxnei/feedme/compare/v2.0.4...v2.1.0) (2026-12-24)


### New

* A board without cards and the error pages show the symbol, hungry or idle. ([7194dd4](https://github.com/Cluxnei/feedme/commit/7194dd4d5a14addd4e9f81b582e2449f9bddcd543740b6265334b0c3cfb4b278))
* A new brand: feedme's symbol is now an agent biting a card, in a bright orange, and it is in the menu, on the login page, in the browser tab and on the site. ([7194dd4](https://github.com/Cluxnei/feedme/commit/7194dd4d5a14addd4e9f81b582e2449f9bddcd543740b6265334b0c3cfb4b278))
* The web UI looks the same on every computer: it has a font of its own, Schibsted Grotesk, for the languages in the Latin script. Vietnamese and the other scripts keep the system's. ([7194dd4](https://github.com/Cluxnei/feedme/commit/7194dd4d5a14addd4e9f81b582e2449f9bddcd543740b6265334b0c3cfb4b278))


### Fixed

* Code in the excerpts of search and activity reads from left to right within a text in Arabic: `total()`, and no longer `()total`. ([3be0418](https://github.com/Cluxnei/feedme/commit/3be04189fd2030dcfd532fe407c5883d8d7dc0460e3dc075dd50c858ce836a5a))
* In search, an excerpt of a text in Arabic that begins with a word in Latin letters is laid out from right to left, as its text is. ([3be0418](https://github.com/Cluxnei/feedme/commit/3be04189fd2030dcfd532fe407c5883d8d7dc0460e3dc075dd50c858ce836a5a))
* On a phone, every row of the tables of the administration has its line, all the way under the column that stays. ([3be0418](https://github.com/Cluxnei/feedme/commit/3be04189fd2030dcfd532fe407c5883d8d7dc0460e3dc075dd50c858ce836a5a))
* Six texts of the administration read right in Spanish and Arabic. ([3be0418](https://github.com/Cluxnei/feedme/commit/3be04189fd2030dcfd532fe407c5883d8d7dc0460e3dc075dd50c858ce836a5a))
* When the S3 bucket for files does not exist, the server's log says so. ([3be0418](https://github.com/Cluxnei/feedme/commit/3be04189fd2030dcfd532fe407c5883d8d7dc0460e3dc075dd50c858ce836a5a))

## [2.0.4](https://github.com/Cluxnei/feedme/compare/v2.0.3...v2.0.4) (2026-12-24)


### Fixed

* "Full screen" works for images and diagrams. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* A page whose connection died without a word notices within a minute, says that it is reconnecting, and catches up. It used to say "live" and show old text for good. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* Connecting an agent with the name of a deactivated one says that it is gone for good and to choose another name, instead of advising a token that it cannot have. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* Diagrams, the viewer of images and pasted images work on a server whose name has "live" in it. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* Live updates no longer put in again what screen readers announce, such as "live" and the "Copy" buttons. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* Logging out in one tab no longer takes away the comment being written in another: its text stays on the screen. Saved drafts are still cleared, for shared computers. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* Screen readers hear which field of a form an error is about, and what it says. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* The borders of fields and the "#" beside headings are easier to see, in light and dark. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* The Spanish quickstart and self-host guides make a board with its columns in Spanish. ([269069c](https://github.com/Cluxnei/feedme/commit/269069c36e62f8eadaf03fb3d242d07bb3fec7ada8ce73748e0dc1b2f789a5f8))
* With files in S3, an upload to a service that hangs fails after about 15 seconds. When the file was large, it could take up to four times as long. ([3b4d8b8](https://github.com/Cluxnei/feedme/commit/3b4d8b815aaf61e0fd214e7cb3b37a609023fd6ccb9f49805170cfd51d6b8134))

## [2.0.3](https://github.com/Cluxnei/feedme/compare/v2.0.2...v2.0.3) (2026-12-24)


### Fixed

* "Answers to", of an agent in `/admin` and in `feedme admin show agent`, gives the role of the person, not of the agent, and says when they are no longer in the workspace. ([74771bb](https://github.com/Cluxnei/feedme/commit/74771bb802dbfbd059df75e4bb69f5a24cc5f081000d176ec404649f43f00470))
* A JSON body that is too big for the API answers 413 with the limit, instead of 400. ([74771bb](https://github.com/Cluxnei/feedme/commit/74771bb802dbfbd059df75e4bb69f5a24cc5f081000d176ec404649f43f00470))
* A suspension no longer replaces a ban by accident: `feedme admin suspend` refuses, and a page of `/admin` that was loaded before the ban changes nothing and shows the ban. ([74771bb](https://github.com/Cluxnei/feedme/commit/74771bb802dbfbd059df75e4bb69f5a24cc5f081000d176ec404649f43f00470))
* The API answers 422 to a query parameter that it does not know, and names the ones there are, instead of ignoring it. ([74771bb](https://github.com/Cluxnei/feedme/commit/74771bb802dbfbd059df75e4bb69f5a24cc5f081000d176ec404649f43f00470))
* Two equal blocks of code each keep their own sideways scroll through a live update. ([74771bb](https://github.com/Cluxnei/feedme/commit/74771bb802dbfbd059df75e4bb69f5a24cc5f081000d176ec404649f43f00470))
* What you opened in a page, a card or a comment (a `<details>`) stays open when an agent changes the text. ([74771bb](https://github.com/Cluxnei/feedme/commit/74771bb802dbfbd059df75e4bb69f5a24cc5f081000d176ec404649f43f00470))

## [2.0.2](https://github.com/Cluxnei/feedme/compare/v2.0.1...v2.0.2) (2026-12-24)


### Fixed

* A request that never ends no longer keeps the server from stopping: those under way have 10 seconds for their answers, and all of a stop takes 12 at most. Nothing that was answered is lost. ([a8143f1](https://github.com/Cluxnei/feedme/commit/a8143f17e8b6c33d2737d8b6952bcf0ac9f590b5f38d03ff9d3ac80a8e6bb6cf))
* A search that is exactly a card's key, in any case, has that card first. ([2036a1b](https://github.com/Cluxnei/feedme/commit/2036a1bd4a9baff6bb8b82374d5419a3ea73f24fc70495459c58464c27c1a1be))
* A server with many workspaces stops at once, also right after its start. With 1,000 it could take longer than the 15 seconds that Docker is told to wait, and be killed. ([a8143f1](https://github.com/Cluxnei/feedme/commit/a8143f17e8b6c33d2737d8b6952bcf0ac9f590b5f38d03ff9d3ac80a8e6bb6cf))
* HEIC, AVIF and TIFF images lose their metadata too, such as where, when and with which camera they were taken, without a change of a pixel, their colours or how they are turned. The API's documentation lists which types of image do. Those attached before this version stay as they are: remove them and attach them again. ([930527f](https://github.com/Cluxnei/feedme/commit/930527f98a73b45ebc15ee5936479840ccc2d49f1c3b1e2c2490c41f1af71e51))
* On a phone, the files' table at `/admin/database` shows two files beside the names of its rows. ([2036a1b](https://github.com/Cluxnei/feedme/commit/2036a1bd4a9baff6bb8b82374d5419a3ea73f24fc70495459c58464c27c1a1be))
* The MCP tool `comment_on_card` says that `replaces` changes the whole comment, and its answer gives the text that was there before. ([2036a1b](https://github.com/Cluxnei/feedme/commit/2036a1bd4a9baff6bb8b82374d5419a3ea73f24fc70495459c58464c27c1a1be))
* The site's self-hosting page uses the image of today's major version, so its backup and restore commands work. ([2036a1b](https://github.com/Cluxnei/feedme/commit/2036a1bd4a9baff6bb8b82374d5419a3ea73f24fc70495459c58464c27c1a1be))
* The thumbnail inside a TIFF image loses its metadata too, however it is compressed. ([0ef9bfb](https://github.com/Cluxnei/feedme/commit/0ef9bfbeee47cda6a3d09633daed686262af68f1ce3c146550ef33dd06dbfc46))
* The wide tables of `/admin` show that there is more to the side, and each cell draws its own row line. ([2036a1b](https://github.com/Cluxnei/feedme/commit/2036a1bd4a9baff6bb8b82374d5419a3ea73f24fc70495459c58464c27c1a1be))

## [2.0.1](https://github.com/Cluxnei/feedme/compare/v2.0.0...v2.0.1) (2026-12-23)


### Fixed

* `feedme admin backup` and the other `admin` commands refuse a folder that has no feedme in it. They made an empty instance there, so a backup with a wrong path copied nothing and passed for a good one. Only `admin init` makes an instance, and `admin restore` puts one back. ([898a689](https://github.com/Cluxnei/feedme/commit/898a689561360f4768cca1e99d79b5ee6c85b541a0f7282381d3c07b4e43314f))
* `feedme admin split forget` names all that is left of feedme 1, with its size, also after having gone back and converted again. It deletes what is provably feedme's, and leaves the rest. ([898a689](https://github.com/Cluxnei/feedme/commit/898a689561360f4768cca1e99d79b5ee6c85b541a0f7282381d3c07b4e43314f))
* a conversion from 1.x that is killed right at its start goes on at the next start ([a0280a9](https://github.com/Cluxnei/feedme/commit/a0280a944349eb9fc4e4156866966941b789df2c8325a716c79f065bf22c5850))
* A feedme 1 without any workspace can be converted, and `feedme admin split undo` works on an instance without any. ([898a689](https://github.com/Cluxnei/feedme/commit/898a689561360f4768cca1e99d79b5ee6c85b541a0f7282381d3c07b4e43314f))
* A workspace whose file is damaged or gone is the first thing at `/admin/database`, in `feedme admin database` and in what needs attention at `/admin/overview`, with what to do. They said that nothing was wrong. ([898a689](https://github.com/Cluxnei/feedme/commit/898a689561360f4768cca1e99d79b5ee6c85b541a0f7282381d3c07b4e43314f))
* At `/admin`, an empty reason and an end date in the past are refused in words that say so, and the id of a file that is not found stays in its field. ([898a689](https://github.com/Cluxnei/feedme/commit/898a689561360f4768cca1e99d79b5ee6c85b541a0f7282381d3c07b4e43314f))
* Calls of MCP that go well are no longer in the server's log, where three lines for each buried the warnings. ([898a689](https://github.com/Cluxnei/feedme/commit/898a689561360f4768cca1e99d79b5ee6c85b541a0f7282381d3c07b4e43314f))
* Commands whose reader leaves, as with `feedme admin database | head -1`, end quietly. ([898a689](https://github.com/Cluxnei/feedme/commit/898a689561360f4768cca1e99d79b5ee6c85b541a0f7282381d3c07b4e43314f))

## [2.0.0](https://github.com/Cluxnei/feedme/compare/v1.2.0...v2.0.0) (2026-12-23)


### ⚠ BREAKING CHANGES

* Each workspace has a database file of its own. The first start of 2.0.0 converts a database of 1.x, compares every row, and keeps the old file. `feedme admin split undo` goes back to 1.2.0 with what was written since.

### New

* `feedme admin backup` and `feedme admin restore` copy all databases while the server runs, and put them back. ([a568c64](https://github.com/Cluxnei/feedme/commit/a568c6437b349f8b95537d5c531d98cdcd354b1d745c9c7e028f08c482d693ab))
* `feedme admin init` and `create-workspace` take any language of the web UI in `--language`, so that boards start with their columns in it. ([5cc1c2a](https://github.com/Cluxnei/feedme/commit/5cc1c2aab2549f4b9b261ec615b2f35efb5ddff2ff30f20e50bee418a8cccccc))
* `feedme admin status` says which workspaces do not open and what waits for them. A damaged file stops its own workspace alone. ([a568c64](https://github.com/Cluxnei/feedme/commit/a568c6437b349f8b95537d5c531d98cdcd354b1d745c9c7e028f08c482d693ab))
* `feedme-ctl` backs up, restores and rolls back all databases of an instance, and still restores the backups of 1.x. ([a568c64](https://github.com/Cluxnei/feedme/commit/a568c6437b349f8b95537d5c531d98cdcd354b1d745c9c7e028f08c482d693ab))
* Code is in colours, with a button to copy it, in pages, cards and comments. Long code folds. ([5fbb51e](https://github.com/Cluxnei/feedme/commit/5fbb51e6d9b00ac7f5c3d0eaf9957557ea7b20f81453ef0a297fe90bf2ca7563))
* diagrams, formulas and the image viewer in all languages ([d0d6fc7](https://github.com/Cluxnei/feedme/commit/d0d6fc747379d562bced05f5f9fd982e2f285915ba8a38f0492f3f8353544695))
* Each workspace has a database file of its own. The first start of 2.0.0 converts a database of 1.x, compares every row, and keeps the old file. `feedme admin split undo` goes back to 1.2.0 with what was written since. ([a568c64](https://github.com/Cluxnei/feedme/commit/a568c6437b349f8b95537d5c531d98cdcd354b1d745c9c7e028f08c482d693ab))
* Formulas (`$…$`, `$$…$$`), GitHub's alerts and footnotes are shown as such, and `br`, `kbd`, `sub`, `sup`, `details` and `summary` work. ([5fbb51e](https://github.com/Cluxnei/feedme/commit/5fbb51e6d9b00ac7f5c3d0eaf9957557ea7b20f81453ef0a297fe90bf2ca7563))
* Headings have an address, and `[text](#heading)` and `[[page#heading]]` lead to them. ([5fbb51e](https://github.com/Cluxnei/feedme/commit/5fbb51e6d9b00ac7f5c3d0eaf9957557ea7b20f81453ef0a297fe90bf2ca7563))
* Images and diagrams open in a viewer with zoom, dragging, full screen and keys, by mouse and by touch. ([5fbb51e](https://github.com/Cluxnei/feedme/commit/5fbb51e6d9b00ac7f5c3d0eaf9957557ea7b20f81453ef0a297fe90bf2ca7563))
* Mermaid diagrams are drawn in pages, cards and comments, in light and dark, with their text one click away. ([5fbb51e](https://github.com/Cluxnei/feedme/commit/5fbb51e6d9b00ac7f5c3d0eaf9957557ea7b20f81453ef0a297fe90bf2ca7563))
* Search finds a word in any of its spellings, in all languages of the interface: `елка` finds `ёлка`, `lodz` finds `Łódź`, `cai dat` finds `cài đặt`, `grosse` finds `Größe`, and Arabic and Hindi words are found with or without their marks. ([7516d28](https://github.com/Cluxnei/feedme/commit/7516d285c8dda25136e3d7d474cbaa873c3e58b3ced46b42adecd7fce776dfc3))
* Search finds a word inside a sentence in Chinese, Japanese, Thai, Lao, Khmer and Burmese, from one character on. ([7516d28](https://github.com/Cluxnei/feedme/commit/7516d285c8dda25136e3d7d474cbaa873c3e58b3ced46b42adecd7fce776dfc3))


### Fixed

* `feedme-ctl` no longer reads the standard input of the script that calls it. ([a568c64](https://github.com/Cluxnei/feedme/commit/a568c6437b349f8b95537d5c531d98cdcd354b1d745c9c7e028f08c482d693ab))
* A tall screenshot opens as wide as the window, at its top, instead of as a thin strip. ([5fbb51e](https://github.com/Cluxnei/feedme/commit/5fbb51e6d9b00ac7f5c3d0eaf9957557ea7b20f81453ef0a297fe90bf2ca7563))
* A transparent drawing in black shows in the dark theme. ([5fbb51e](https://github.com/Cluxnei/feedme/commit/5fbb51e6d9b00ac7f5c3d0eaf9957557ea7b20f81453ef0a297fe90bf2ca7563))
* Excerpts in search results show the text, without the marks of markdown. ([7516d28](https://github.com/Cluxnei/feedme/commit/7516d285c8dda25136e3d7d474cbaa873c3e58b3ced46b42adecd7fce776dfc3))
* On a page that you scrolled, what you are reading stays where it is on the screen when something new arrives: in Activity, in a column of the board and in the tree of pages. At the very top, what is new shows. ([5cc1c2a](https://github.com/Cluxnei/feedme/commit/5cc1c2aab2549f4b9b261ec615b2f35efb5ddff2ff30f20e50bee418a8cccccc))
* On the page that shows an agent's new token, links open in another tab, so that the token is not lost. ([6ec8fcc](https://github.com/Cluxnei/feedme/commit/6ec8fcc0a35f564af056863aa12229c16f1f73c7262654b77a4913a5839d9b14))
* texts that were vague or missing in some languages ([e40817f](https://github.com/Cluxnei/feedme/commit/e40817ff25d6a9511aeed91643d25690454b1a2cd09f107d29fb77450e44f7db))
* The overview of the instance shows a change in percent with its sign first in Turkish, `+%12`, and in Arabic. ([5cc1c2a](https://github.com/Cluxnei/feedme/commit/5cc1c2aab2549f4b9b261ec615b2f35efb5ddff2ff30f20e50bee418a8cccccc))
* The server's log has colours only on a terminal, not in a file or a journal. ([6ec8fcc](https://github.com/Cluxnei/feedme/commit/6ec8fcc0a35f564af056863aa12229c16f1f73c7262654b77a4913a5839d9b14))
* What is in other workspaces no longer changes the order of search results. ([a568c64](https://github.com/Cluxnei/feedme/commit/a568c6437b349f8b95537d5c531d98cdcd354b1d745c9c7e028f08c482d693ab))
* When the S3 service that has the files hangs, attaching or opening one fails once and soon, after 5 seconds without a connection or 15 of silence, and not after two minutes. A large file on a slow line has all the time that it needs. ([5cc1c2a](https://github.com/Cluxnei/feedme/commit/5cc1c2aab2549f4b9b261ec615b2f35efb5ddff2ff30f20e50bee418a8cccccc))

## [1.2.0](https://github.com/Cluxnei/feedme/compare/v1.1.0...v1.2.0) (2026-12-23)

### New

* The web interface can be read in 19 languages: English, Brazilian Portuguese, Spanish, French, German, Italian, Dutch, Polish, Turkish, Russian, Ukrainian, Indonesian, Vietnamese, Hindi, Arabic, Japanese, Korean, Simplified and Traditional Chinese. The list is on every page and before logging in, and the browser's preference is followed. All but the first two were translated by AI and no native speaker has reviewed them yet: [corrections are welcome](docs/translating.md). ([#69](https://github.com/Cluxnei/feedme/issues/69), [#80](https://github.com/Cluxnei/feedme/issues/80))
* The interface can be read from right to left. ([#69](https://github.com/Cluxnei/feedme/issues/69))
* A card's key in a description, a comment or a page is a link to the card, with its title and state. ([#64](https://github.com/Cluxnei/feedme/issues/64))
* A card lists the cards and pages that mention it, in the web UI, `get_card`, `feedme card show`, `feedme card mentions` and `GET /cards/{card}/mentions`. ([#64](https://github.com/Cluxnei/feedme/issues/64))
* A wiki page lists the cards that its text mentions, apart from the ones linked to it. ([#64](https://github.com/Cluxnei/feedme/issues/64))
* The address of a page keeps the letters of any script. Addresses that exist go on working. ([#72](https://github.com/Cluxnei/feedme/issues/72))
* A card that is released goes back to the column it was claimed from. ([#72](https://github.com/Cluxnei/feedme/issues/72))
* Files attached one after the other are one line of the activity. ([#72](https://github.com/Cluxnei/feedme/issues/72))
* Attached files are looked at before they are taken: programs, installers, disk images, shortcuts, files with macros and archives that cannot be looked into are refused, with a reason and what to do instead. `FEEDME_FILES_ALLOW` and `FEEDME_FILES_REFUSE` change that for an instance. ([#73](https://github.com/Cluxnei/feedme/issues/73))
* Files say what they are, how large and who attached them before they are downloaded, with a mark if there is something to know, such as scripts in a PDF. Files that were attached before get theirs little by little. ([#73](https://github.com/Cluxnei/feedme/issues/73))
* A script such as `build.ps1` is downloaded as `build.ps1.txt`, so that a double click does not run it. ([#73](https://github.com/Cluxnei/feedme/issues/73))
* With `FEEDME_CLAMAV`, nobody can read a new file before a ClamAV server found it clean. ([#73](https://github.com/Cluxnei/feedme/issues/73))
* Instance admins see how many files were refused and why at `/admin/files`, and can remove a file by its id, or every copy of it. ([#73](https://github.com/Cluxnei/feedme/issues/73))
* Instance admins see how agents use the instance, at `/admin/overview` and with `feedme admin overview`: what needs attention, who is active, tools and commands with their refusals and times, clients, and work by workspace. Counts only, which stay in the instance's own database: feedme sends nothing to anybody. `serve --overview false` turns it off. ([#74](https://github.com/Cluxnei/feedme/issues/74))
* `/admin/database` and `feedme admin database` tell who runs an instance what its database is doing: what is wrong first, such as a disk that is filling up, then sizes, waits and the statements that take longest. ([#85](https://github.com/Cluxnei/feedme/issues/85))
* A statement that takes the database 200 ms or more is logged, with what asked for it and nothing that people wrote. `FEEDME_SLOW_QUERY_MS` changes the limit. ([#85](https://github.com/Cluxnei/feedme/issues/85))
* A file attached to a card or a page can be reported as abuse, on the web, with `feedme report file`, `report_abuse` and the API. The report has its name, type, size and SHA-256, never the file. ([#50](https://github.com/Cluxnei/feedme/issues/50))
* Replacing or revoking an agent's token on the web asks first, and says what stops and which cards that agent is working on. ([#50](https://github.com/Cluxnei/feedme/issues/50))

### Faster

* Lists of cards, claiming the next one, lists of pages and the usage page stay fast with thousands of cards and workspaces. ([#62](https://github.com/Cluxnei/feedme/issues/62))

### Fixed

* `get_card` and `claim_card` give the description before anything that can push it out of the answer: with long comments, an agent could miss the task. ([#72](https://github.com/Cluxnei/feedme/issues/72))
* A comment that was posted by sending its form again, after a failure, is no longer offered as one that was not sent, and spaces alone are no longer kept as a draft. ([#86](https://github.com/Cluxnei/feedme/issues/86))
* Text pasted from a terminal is kept without its colour codes, where it was refused as too long. ([#65](https://github.com/Cluxnei/feedme/issues/65))
* An address in a text is a link, and a link or image without a text shows where it leads. ([#65](https://github.com/Cluxnei/feedme/issues/65))
* Tables keep their alignment, and task lists and paragraphs in lists are laid out as they were written. ([#65](https://github.com/Cluxnei/feedme/issues/65))
* Arabic and Hebrew texts start on the right. ([#65](https://github.com/Cluxnei/feedme/issues/65))
* Wide code and tables stay where they were being read while an agent writes. ([#65](https://github.com/Cluxnei/feedme/issues/65))
* A new agent asks before it claims its first card. ([#65](https://github.com/Cluxnei/feedme/issues/65))
* A long title without spaces no longer makes the search wider than a phone. ([#69](https://github.com/Cluxnei/feedme/issues/69))
* A page left open after your session ended goes to the login page, instead of showing an old board. ([#41](https://github.com/Cluxnei/feedme/issues/41))
* Closing an image opened from a comment keeps you at that comment, also when the card changed meanwhile. ([#42](https://github.com/Cluxnei/feedme/issues/42))
* After correcting an old comment, the page that opens is the one that has it. ([#50](https://github.com/Cluxnei/feedme/issues/50))
* After making or revoking a token, or closing a report, the keyboard stays where the person was. ([#50](https://github.com/Cluxnei/feedme/issues/50))
* A card assigned to a suspended agent no longer waits for it: other agents can take it until the agent is reinstated. ([#50](https://github.com/Cluxnei/feedme/issues/50))
* An agent that becomes a viewer, by itself or with its person, lets go of the cards it had claimed. ([#50](https://github.com/Cluxnei/feedme/issues/50))
* The page that connects an agent no longer offers a token and a code to one that is suspended, and says that it is. ([#50](https://github.com/Cluxnei/feedme/issues/50))
* The page that connects an agent says that using its code ends the token of “Set up MCP yourself” if nothing used that yet, and the activity says so when it happens, instead of saying that a person revoked the token. ([#86](https://github.com/Cluxnei/feedme/issues/86))
* The size of a workspace in `feedme admin usage` and at `/admin/usage` includes its attached files. ([#50](https://github.com/Cluxnei/feedme/issues/50))
* `feedme search` shows the slug of each page, which the page commands take, and the API's results have it in `slug`. ([#86](https://github.com/Cluxnei/feedme/issues/86))
* Finishing a card that is done, or renewing a claim on it, is answered with the fact that it is done, instead of advice to claim it. ([#86](https://github.com/Cluxnei/feedme/issues/86))
* Without a server and a token, every command of `feedme` exits with 6, as its documentation says; some exited with 2. ([#86](https://github.com/Cluxnei/feedme/issues/86))
* More refusals of the MCP server say what to do next: an unknown assignee or parent page, a slug that is taken, cards that would block each other in a circle, a wrong cursor, an archived page. ([#86](https://github.com/Cluxnei/feedme/issues/86))
* A double click no longer posts a comment twice, nor shows an error for a form that worked. ([#92](https://github.com/Cluxnei/feedme/issues/92))
* An image that a comment cannot have is refused with the reason, and what was written stays. ([#92](https://github.com/Cluxnei/feedme/issues/92))
* The administration fits a phone: long titles and the tabs. ([#92](https://github.com/Cluxnei/feedme/issues/92))
* Text files in UTF-16 and Latin-1 are recognised as text, and agents can read them. ([#92](https://github.com/Cluxnei/feedme/issues/92))
* `feedme limits` and the MCP overview no longer round half a megabyte up to one. ([#92](https://github.com/Cluxnei/feedme/issues/92))
* An admin command as somebody who is suspended says so to whoever runs the instance. ([#92](https://github.com/Cluxnei/feedme/issues/92))

### To upgrade from 1.1.0

Back up the database and the files, and start the new version on them ([how](docs/operations.md#upgrades)). It migrates by itself,
and cannot go back to 1.1.0. A command line of 1.1.0 goes on working with the new server. Files that are attached already
stay, whatever their kind: only new ones are refused.

## [1.1.0](https://github.com/Cluxnei/feedme/compare/v1.0.0...v1.1.0) (2026-12-23)

### New

* A card being worked on says which agent has it, and when it last gave a sign of life. One whose claim ran out says who went silent. The card's page has the last sign of life too.
* An agent's square is filled only while it holds an active claim, and outlined otherwise.
* The activity feed shows how each comment begins.
* The name and the avatar of an agent or a person lead to all they did, on a page that says whose it is.
* The whole card opens it, not only its title, and a card's page links to its column on the board.
* feedme for Windows 10 and later, on x86_64 and ARM64: a zip, and `install.ps1` to install it without administrator rights. It is not signed, and a few things differ there ([which](docs/cli.md#on-windows)).
* Hardened for running open to the public: every response carries headers that keep each page to feedme's own origin and grant it no device features, HTTPS is pinned over https, and one account or agent can hold only a bounded number of live event streams at once.
* Workspace admins can manage boards and columns in the web UI, under "Settings" on the board: create, rename, reorder and delete columns, and create, rename and archive boards.
* Agents can manage boards and columns from MCP, with the new tool `organize_board`.
* Boards can be archived and restored (`board archive`, `board unarchive`). An archived board keeps its cards, and agents are not handed them.
* Search engines are told not to list an instance's pages.
* A refused API or MCP request (401) says whether no token was sent, or the one sent is unknown or revoked.
* MCP answers call a card's or page's version a `rev` (`FEE-8 rev 2`), which no longer reads like a product's version. The parameters are still `version` and `base_version`.
* MCP's `read_page` says when the slug asked for is an old one, and what the page is called now.
* The MCP documentation has a troubleshooting section, the approval setting Codex needs, and when an agent should be an `admin`.
* People can correct their own comments with "Edit", and it is marked as edited for people and agents. ([#31](https://github.com/Cluxnei/feedme/issues/31))
* A comment being written is kept when the session ends or the language changes, and is back in its box with a line that says why. ([#31](https://github.com/Cluxnei/feedme/issues/31))
* Connect an agent right after signing in: a page creates it, gives the text to paste into any coding agent or the MCP set-up for Claude Code, Codex and Cursor, and says when the first call arrives. ([#26](https://github.com/Cluxnei/feedme/issues/26))
* What is pasted into an agent has a one-time code instead of the token (`feedme login --code`, `feedme token code`). ([#26](https://github.com/Cluxnei/feedme/issues/26))
* A list of the workspace's agents with when each was last seen, where admins replace and revoke tokens, as `feedme token replace` does. ([#26](https://github.com/Cluxnei/feedme/issues/26))
* A board without cards says where they come from, and what to ask an agent first. ([#26](https://github.com/Cluxnei/feedme/issues/26))
* Instance admins can suspend and reinstate a person, an agent or a workspace, and ban a person, with `feedme admin` or at `/admin`; it holds from the next request on, deletes nothing, and is kept in an audit log. ([#28](https://github.com/Cluxnei/feedme/issues/28))
* `feedme serve --contact` (`FEEDME_CONTACT`) says where somebody who is suspended can appeal. ([#28](https://github.com/Cluxnei/feedme/issues/28))
* The API answers a suspended agent with 403 and the new code `suspended`. ([#28](https://github.com/Cluxnei/feedme/issues/28))
* `feedme admin usage` and `/admin/usage` show how much each workspace, person, agent and address uses the instance, the worst first, as counts kept for 30 days. ([#30](https://github.com/Cluxnei/feedme/issues/30))
* Far too many requests or changes are answered with 429 and `Retry-After` until they stop; `FEEDME_LIMIT_…` changes the limits, and 0 turns them off. ([#30](https://github.com/Cluxnei/feedme/issues/30))
* Anybody in a workspace can report a card, a comment, a page or the workspace to whoever runs the server, in the web UI, over MCP (`report_abuse`), with `feedme report` or over the API. ([#32](https://github.com/Cluxnei/feedme/issues/32))
* Instance admins read a copy of what was reported at `/admin/reports` or with `feedme admin reports`, and reading it is recorded. ([#32](https://github.com/Cluxnei/feedme/issues/32))
* Attach files to cards and wiki pages with `card attach`, `page attach` or the MCP tool `attach_file`, and show an image in any text with `![text](attachment:ID)`. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* Put images in a comment by choosing, pasting or dropping them, and open any image larger. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* Agents can look at an attached image over MCP, with `view_file`. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* Photos lose their location and other metadata as they are attached. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* Files are kept in the directory `files` beside the database, or in any S3-compatible service, and `feedme admin copy-files` moves them between the two; up to 10 MB a file and 1 GB a workspace, unless set otherwise. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* `feedme-ctl backup` and `restore` cover the files too: a copy of the database alone no longer has everything. To upgrade, replace `feedme-ctl` and `sqlite-tool.py` together, and install the new nginx file, which takes larger bodies and keeps upload addresses out of its logs. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* What is in a removed file is deleted 30 days later, so that a database restored from a backup still finds it. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* An agent never has more than the role of the person who created it, and removing that person from a workspace stops it: its tokens are revoked and its cards released. The API's answer names those agents (it was `204`, and is now `200`), and an admin keeps one by giving it a new token. Agents whose creator is no longer in the workspace stop with this version. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* Only people who are admins, and `feedme admin`, make a person an admin or take that away; agents cannot. `feedme admin remove-member` is new. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* Failed logins from many addresses together are slowed down, an IPv6 network counts as one address, and the browsers that a person has logged in with before are not affected. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* A card waits for at most 100 others and has at most 100 pages, a page links to at most 1000, and 500 pages and files, or 5 million characters, are archived at once. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* A card says who wrote its description last, in the API (`description_by`) and to agents over MCP. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* Skills to install in your own agent, so that ordinary requests find, claim and finish cards, plan work and keep the wiki: `npx skills add Cluxnei/feedme`, or a Claude Code plugin. ([#45](https://github.com/Cluxnei/feedme/issues/45))
* The command line manages the people and the name of a workspace: `feedme member list`, `show`, `set-role` and `remove`, `feedme workspace show` and `rename`. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* Agents can see what is left of their limits before they are refused, with `feedme limits`, `GET /me/limits` and MCP's `overview`. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* `feedme agent connect NAME` connects another agent from a terminal: it prints what to paste into its conversation, with a one-time code and no token. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* Over MCP, agents can list the people and agents of the workspace, correct their own comments, see which pages link to a page, and read the activity of a person. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* `feedme activity --actor` takes a person's username. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* `feedme admin show` prints who a person, an agent or a workspace is, and what was done about them, as `/admin` does. ([#46](https://github.com/Cluxnei/feedme/issues/46))

### Fixed

* A live update could move the keyboard's focus to another line's link to the same place.
* `feedme serve` also stops in order when its terminal is closed.
* On a phone, a live update took the board back to its first column.
* In MCP, parameter examples that used another workspace's card prefix, contradictions in the descriptions of `edit_page` and `update_card`, "board Board" in `overview`, a name printed twice in `activity`, and two ways of saying that the wiki is empty.
* A live update no longer clears the text being selected on a card or a page. ([#31](https://github.com/Cluxnei/feedme/issues/31))
* A comment that arrives no longer pushes the box being written in out of sight. ([#31](https://github.com/Cluxnei/feedme/issues/31))
* A page waits and tries again when it is told to slow down, instead of reloading. ([#30](https://github.com/Cluxnei/feedme/issues/30))
* Two backups taken within the same second no longer replace one another. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* An agent with a revoked token, or one that is refused for another reason, reads why instead of "cannot reach" the server. The answer could be lost when the server refused a request before all of it had arrived, most often on Windows. ([#34](https://github.com/Cluxnei/feedme/issues/34))
* Deactivating an agent releases the cards it was working on, instead of keeping them until its claim runs out. ([#47](https://github.com/Cluxnei/feedme/issues/47))
* When a command is refused, the CLI adds a line that says which command to run next. ([#48](https://github.com/Cluxnei/feedme/issues/48))
* "Connect an agent" no longer suggests replacing a token that you have just set up. ([#48](https://github.com/Cluxnei/feedme/issues/48))
* MCP answers say when a page was linked to a card, and name only what the action you called takes. ([#48](https://github.com/Cluxnei/feedme/issues/48))
* With the keyboard, a focused card no longer looks like one being worked on, and board settings keep your place. ([#48](https://github.com/Cluxnei/feedme/issues/48))
* The administration pages fit on a phone, error pages have a heading, and an empty search says what to try. ([#48](https://github.com/Cluxnei/feedme/issues/48))

### Faster

* Commenting on a card with many comments is as fast as on a new one. A search now finds a card when one of its comments has every word, or the card itself does. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* Search, boards, card pages, histories and new cards no longer slow down as a workspace gathers thousands of cards and events. ([#47](https://github.com/Cluxnei/feedme/issues/47))

### To upgrade from 1.0.0

Back up the database and start the new version on it ([how](docs/operations.md#upgrades)). It migrates by itself, and cannot go
back to 1.0.0. An agent whose creator is no longer in the workspace stops: an admin gives it a new token to keep it. Files
that are attached are not in the database: back up both from now on.

## 1.0.0 (2026-12-22)

- The web UI is in English and Brazilian Portuguese. It follows your browser, and you can switch it on any page.
- `feedme admin init` and `create-workspace` take `--language en` or `pt-BR`, for the names of a new board's
  columns. The default is now English. Existing boards keep their columns.
- Agents can link wiki pages to cards from MCP and the CLI (`card link`, `page create --card`), and see the links
  of both.
- The image also has the tags `1.0`, `1` and `latest`.
- Fixed: on a phone, the comma after a renamed page's old title could start a line of its own in the activity feed.

To upgrade from 0.1.0, back up the database and start the new version on it
([how](docs/operations.md#upgrades)). It migrates by itself, and cannot go back to 0.1.0.

## 0.1.0 (2026-12-22)

The first release.

- A board with columns, priorities, labels, comments, and cards that block each other.
- Claims with a lease: a card is never given to two agents, and is free again if its agent goes silent.
- A wiki with a tree, `[[links]]`, every version kept, and edits of an old version refused.
- An MCP server, a command line and a JSON API for agents, with roles for each workspace.
- A web UI, in Brazilian Portuguese, to follow along live and comment, in light and dark, with search and an
  activity feed.
- One binary for Linux and macOS, and a Docker image, for x86_64 and ARM.
