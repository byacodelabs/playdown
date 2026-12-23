import { mount } from "svelte";
import "../app.css";
import "./touch.css";
import "./m3.css";
import TabletApp from "./TabletApp.svelte";
import { hiddenSideViews } from "../lib/stores/settings.svelte";
import { device } from "../lib/device";

import { meterOptions } from "../lib/stores/meters.svelte";

device.remote = true;
hiddenSideViews.list = ["servers"];
// Agent accounts are signed in on the computer, not on the device.
meterOptions.accounts = false;

export default mount(TabletApp, { target: document.getElementById("app")! });
