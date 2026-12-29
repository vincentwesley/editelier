# README demo video: 60-second shot list

For recording on Vin's Windows PC. Every label in **bold** is the app's own wording. One take per shot is easiest: mistakes stay small, and Editelier itself can join the shots afterwards.

## Get ready (once)

1. **Clips:** three of your own, 10 to 20 seconds each, landscape, with no people, number plates, screens or shop logos in them. Something that moves and has colour works best: a street from above, the sea, a train window. Name them `one.mp4`, `two.mp4` and `three.mp4`.
2. **Music:** something you made or have a licence for, as `music.mp3` or `.wav`. No licence you can point to means no music. The README copy is silent anyway, so this is only seen.
3. Put all four files in one empty folder, so nothing else shows in the file picker.
4. **The app:** the newest build, dark theme, window maximised. Turn on Windows' **Do not disturb** so no message pops up.
5. **Recorder:** Snipping Tool. Press **Windows + Shift + R**, drag around the Editelier window, then **Start**. Recordings land in `Videos\Screen Recordings` ([Microsoft](https://www.microsoft.com/en-us/windows/learning-center/how-to-use-snipping-tool-on-windows-screenshots-shortcuts-and-screen-recordings)).
6. Do the whole list once without recording. Move the mouse slowly, and rest it a second on a button before you click.

## The shots

| # | Time | On screen | Clicks |
|---|---|---|---|
| 1 | 0:00 to 0:05 | A new project | On the start screen pick **YouTube video**, type `Demo` in **Project name**, click **Start editing** |
| 2 | 0:05 to 0:13 | Import | Click **Import media**, choose all four files, open. Wait until they show in **Media**. Click the **+** beside `one.mp4`, then beside `two.mp4`, then beside `three.mp4`. Click **Fit** |
| 3 | 0:13 to 0:20 | Trim | Click a third of the way into the first clip on the timeline ruler, so the playhead sits there. Click **Trim start**. The front goes and the rest moves up |
| 4 | 0:20 to 0:26 | Split | Put the playhead in the middle of the second clip. Click **Split** |
| 5 | 0:26 to 0:32 | Join | Click the first half of the split clip, then **Delete**. The gap closes and the clips on either side now meet. Press **Space** to play across the cut, **Space** again to stop |
| 6 | 0:32 to 0:40 | Title | Press **Home**. Click **Add title**. In **Inspector**, change **Text** to `Three clips, one minute`, and **Position** to **Lower third** |
| 7 | 0:40 to 0:46 | Music | Click the **+** beside `music.mp3`, then click the new clip on the Music track to select it. In **Inspector**, drag **Volume** down a little and **Fade out** up to about two seconds |
| 8 | 0:46 to 0:52 | Colour | Click the first clip on the timeline, open **Looks**, click a look, drag **Strength** down and back up |
| 9 | 0:52 to 1:00 | Export | Click **Export**. **YouTube 1080p** is already chosen. Click **Export** in the window, wait for "Exported to", click **Show in folder** |

About shot 5: the app has no Join button. Clips on the main track always sit end to end, so taking a piece out is what joins the two sides.

If a shot runs long, cut the waiting (import and export progress), not the clicks.

## Put it together

1. Make a new Editelier project, import the recordings, trim each one, add them in order, and export with **YouTube 1080p**. Watch it once from start to end, looking for anything private: file names, other windows, notifications.
2. **Shrink it for the README.** GitHub takes `.mp4`, `.mov` and `.webm` videos of up to 10 MB on a free account, and recommends H.264 ([GitHub](https://docs.github.com/en/get-started/writing-on-github/working-with-advanced-formatting/attaching-files)). In PowerShell, in the folder with the export:
   ```powershell
   ffmpeg -i Demo.mp4 -vf "scale=1280:-2,fps=30" -c:v libx264 -preset slow -crf 28 -an -movflags +faststart demo-readme.mp4
   (Get-Item demo-readme.mp4).Length / 1MB
   ```
   If the last line says more than 9.5, run it again with `-crf 31`. The FFmpeg here is the one already on the PC for tests; it isn't part of the app.
3. On GitHub, open `README.md`, click the pencil, drag `demo-readme.mp4` onto an empty line under the first paragraph, wait for the link to appear, and propose the change as a pull request.
4. Above the video, add one line saying what happens in it, for people who can't watch it: "A one-minute edit: import three clips, trim, split, cut a piece out, add a title, music and a colour look, and export in 1080p."
