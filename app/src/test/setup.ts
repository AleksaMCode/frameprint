// Runs before every component test: the window's styles, as main.ts loads
// them in the app, so layout checks see what users see.
import "../app.css";

// Components are mounted in a <div> added to <body>; like #app in the real
// window, it fills the viewport, so the layout is sized by the window.
const style = document.createElement("style");
style.textContent = "body > div { height: 100%; }";
document.head.append(style);
