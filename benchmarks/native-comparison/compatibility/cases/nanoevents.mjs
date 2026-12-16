import {createNanoEvents} from "nanoevents"; const e=createNanoEvents();e.on("ping",v=>console.log(v));e.emit("ping",7);
