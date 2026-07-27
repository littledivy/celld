import "./style.css";

interface Message {
  id: string;
  name: string;
  text: string;
  sentAt: number;
}

const room = location.hash.slice(1).replace(/[^a-z0-9-]/gi, "").slice(0, 40) || "lobby";
const list = document.querySelector<HTMLOListElement>("#messages")!;
const form = document.querySelector<HTMLFormElement>("#chat-form")!;
const name = document.querySelector<HTMLInputElement>("#name")!;
const input = document.querySelector<HTMLInputElement>("#message")!;
const status = document.querySelector<HTMLElement>("#status")!;
document.querySelector("#room-name")!.textContent = room;
name.value = localStorage.getItem("chat-name") ?? "";

function append(message: Message) {
  if (document.getElementById(message.id)) return;
  const item = document.createElement("li");
  item.id = message.id;
  const author = document.createElement("strong");
  author.textContent = message.name;
  const body = document.createElement("span");
  body.textContent = message.text;
  item.append(author, body);
  list.append(item);
  item.scrollIntoView({ block: "nearest" });
}

const protocol = location.protocol === "https:" ? "wss:" : "ws:";
const socket = new WebSocket(`${protocol}//${location.host}/api/rooms/${room}`);
socket.addEventListener("open", () => {
  status.textContent = "Live";
  form.querySelector("button")!.removeAttribute("disabled");
});
socket.addEventListener("close", () => {
  status.textContent = "Disconnected — reload to reconnect";
  form.querySelector("button")!.setAttribute("disabled", "");
});
socket.addEventListener("message", (event) => {
  const value = JSON.parse(String(event.data)) as Message | { type: "history"; messages: Message[] };
  if ("type" in value) value.messages.forEach(append);
  else append(value);
});

form.addEventListener("submit", (event) => {
  event.preventDefault();
  const sender = name.value.trim();
  const text = input.value.trim();
  if (!sender || !text || socket.readyState !== WebSocket.OPEN) return;
  localStorage.setItem("chat-name", sender);
  socket.send(JSON.stringify({ name: sender, text }));
  input.value = "";
  input.focus();
});
