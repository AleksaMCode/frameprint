import { mount } from "svelte";
import App from "./App.svelte";
import "./app.css";
import "./splash.css";
import { logUncaughtErrors } from "./lib/log";
import { playSplash } from "./splash";

logUncaughtErrors();

const target = document.getElementById("app");
if (target === null) {
  throw new Error("the page has no #app element");
}
// The window is mounted under the splash, so it is ready when the splash goes.
void playSplash(document.getElementById("splash"));
export default mount(App, { target });
