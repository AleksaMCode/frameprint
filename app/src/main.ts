import { mount } from "svelte";
import App from "./App.svelte";
import "./app.css";
import { logUncaughtErrors } from "./lib/log";

logUncaughtErrors();

const target = document.getElementById("app");
if (target === null) {
  throw new Error("the page has no #app element");
}
export default mount(App, { target });
