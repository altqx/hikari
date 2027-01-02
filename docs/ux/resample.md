# Resample subtitles

Subtitles › Resample subtitles (`src/ui/ResampleWindow.qml`, `changeResolution` in `src/application/resample.cpp`) fits the subtitles to another resolution. Its strings live in the window's own context. DS reviewed this spec; the owner decided Q807.

## Rows

In this order:

1. Subtitles and Target, each with "From subtitles" and "From video", then the scale hint (as today).
2. **Aspect ratio** with its hint, then **Edges**. Both show only when the two sizes differ in shape by more than 1 % (Q583's rule, as the resolution question uses).
3. **YCbCr matrix** with its hint, always shown.
4. "Adjust 3D rotations" (as today).
5. Resample and Cancel.

## Aspect ratio

Segmented buttons, "Keep it | Stretch | Letterbox | Crop". The hint under them says what the selected one does. "Border" is not used: in ASS it means the outline.

| Choice | Hint | What the code does |
| --- | --- | --- |
| **Keep it** (default) | Text keeps its proportions. Positions follow the new picture. | Today's Resample. |
| **Stretch** | Text stretches with the picture. | Today's stretch: Scale X or Y × the larger ratio ÷ the smaller. |
| **Letterbox** | The video adds bars around the picture the subtitles were made for. Signs stay on what they mark. | Aegisub's add borders: the edges grow equally on the sides (new picture wider) or at the top and bottom (taller), so the old picture fits the new shape, then scales evenly. |
| **Crop** | The video cuts off the edges of the picture the subtitles were made for. Signs stay on what they mark. | Aegisub's remove borders: the same edges, negative. |

The four segments and the Letterbox hint fit today's window width without wrapping, at 1366 × 768 in every theme.

## Edges

A disclosure named "Edges", collapsed at first. Collapsed with any value other than 0, its trailing text lists the values in `muted`, for example "Top 120 · Bottom 120".

Open, it holds two rows of spin boxes, each with its label in front: Left and Right, then Top and Bottom. Each shows "px" in its unit slot. A check box, "Same on both sides", is on by default (Aegisub's Symmetrical): while it is on, Right follows Left and Bottom follows Top, and the Right and Bottom boxes are disabled. The hint is "Added to (+) or cut from (−) each edge of the subtitles' picture before it is scaled."

Letterbox and Crop fill the edges in; Keep it and Stretch set them to 0. Typing a number selects none of the four buttons, and the Aspect ratio hint says "Custom edges. Text keeps its proportions." Any shape difference that is left is kept as Keep it keeps it (Q807 = A; Aegisub's Manual mode stretches instead).

The edges shift every position, margin and clip by the left and top edge before scaling, as Aegisub's resampler does. A set layout resolution follows Aegisub 3.5.1: LayoutResY grows or shrinks with the top and bottom edges (`LayoutResY + round(LayoutResY × (top + bottom) ÷ subtitles' height)`), and LayoutResX follows it and the change of shape.

## YCbCr matrix

A dropdown with the raw names Script properties uses. The first row keeps the subtitles' matrix ("Keep TV.601"); when a video is open its matrix comes next, marked "(video)"; the other matrices follow. Choosing another one converts the colours as the matrix question's "Convert colours and set to …" does (#1356) and sets the matrix. The hint is "Colours are converted so that they look the same under the new matrix." With no matrix or `None`, the dropdown is disabled and the hint says "The subtitles have no YCbCr matrix to convert from."

## Undo

Resampling is one undo step, and a matrix change made in the window is part of it.

## When a video opens

Opening a video never blocks the editor. What it has to ask shows in one bar under the tabs, one question at a time, and nothing in the Document changes until a button is pressed (`src/app/src/video_questions.rs`). The most important question comes first:

| Question | Main button | Other buttons |
| --- | --- | --- |
| A subtitle file with the video's name is next to it | Open subtitles | Video only |
| The video's size differs from the script resolution | Resample | Keep as is, More options… |
| The YCbCr matrix is missing or differs | Set to the video's | Leave unset or Keep, More options… |
| The layout resolution is missing | Set to the video's | Leave unset, More options… |
| The layout resolution differs | Keep | Set to the video's, More options… |
| The video doesn't say its matrix; the video is HDR or wide gamut | none | Details |

- **Resample** in the bar is the comparison window's default answer: it also sets a missing layout resolution to the video's.
- **More options…** on the size question opens the comparison window described in [visual-language.md](visual-language.md#the-resolution-question). It doesn't block the editor. Esc or its close button goes back to the bar without an answer, and it closes by itself when its question no longer applies. On the other questions, More options… and Details open the message box with the explanation, every choice and "Don't ask again".
- **×** is the same as keeping or leaving things as they are.
- **Undo.** Each answer that changes the Document is one undo step, and a notice offers Undo.
- **Settings.** "Don't ask again" and the rows in Settings › Video work as before. A saved action applies as soon as the video opens, but waits while the subtitles next to the video are still offered.
- **Where it applies.** The bar belongs to one Document and one video. It hides while another tab is shown or the video is closed, and comes back with them. Answered questions aren't asked again until the user opens a video in that tab. A question that an edit or Undo settles goes away by itself.
- **Full screen.** The bar waits in the main window and shows when full screen ends.

A script that needs a script resolution the file doesn't give still asks in its own dialog and waits for the answer (`src/automation-ui/src/resolution_ui.rs`).
