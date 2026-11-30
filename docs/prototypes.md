# Build a clickable prototype

A prototype lets you try a design as a sequence of screens. Press **Play** in the editor toolbar to open the preview. Click the controls you wired, use **Restart** to return to the first screen, or press **Escape** to return to editing.

## Link two screens

1. Create two top-level frames on the same page and name them **Welcome** and **Details**.
2. Select **Welcome**. In the right sidebar, open **Style → Prototype** and choose **Create prototype**. Enable **Start playback here**.
3. Select a button layer inside **Welcome**. In its **Prototype** section, set **On click → Navigate to frame** to **Details**.
4. To add a way back, create a prototype on **Details**, then link a button inside it to **Welcome**.
5. Press **Play**. Try both buttons, then click **Restart**.

Frame links switch screens immediately. A destination frame can open without a prototype of its own. Add one when you need to wire controls on that screen.

## Animate a change within one screen

1. Open a frame's **Prototype** section. Under **Edit state**, add a state with **+** and give it a name such as **Layers closed**.
2. Select the sidebar layer. In **Layers closed**, use **Layer overrides** to change its position, width, or opacity. Use **Reset** beside a field to restore the layer's underlying value.
3. Select the toggle layer. Switch **Edit state** to **Default** and set its **On click** state target to **Layers closed**. Set the **Morph** duration in milliseconds.
4. Switch **Edit state** to **Layers closed** and wire the toggle back to **Default**.
5. Press **Play** and test both directions. The reverse morph can start while the first one is still running. With reduced motion enabled, state changes happen immediately.

A click can navigate to a frame or change state. To change an existing frame link to a state change, clear the frame destination first.

## When Play shows the canvas

Check that you're on the page containing the prototype and that the starting frame is visible and has a nonzero size. Sketch tries the designated starting frame, the selected frame, then other playable frames on the current page. If none can play, the toolbar opens the regular canvas preview.

Playback leaves your authored states and design edits intact. To change the flow, exit the preview and edit it in **Style → Prototype**.
