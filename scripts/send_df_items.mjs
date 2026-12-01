import { readFileSync } from 'node:fs';

const path = process.argv[2];
if (!path) {
  console.error('Usage: node scripts/send_df_items.mjs PATH_TO_DF_ITEMS_JSON');
  process.exit(2);
}

let items;
try {
  items = JSON.parse(readFileSync(path, 'utf8'));
} catch (error) {
  console.error(`Cannot read DF item list: ${error.message}`);
  process.exit(1);
}

if (!Array.isArray(items) || items.length === 0 ||
    items.some(item => typeof item.item_nbt !== 'string')) {
  console.error('Expected a nonempty DF item list with item_nbt strings.');
  process.exit(1);
}

const socket = new WebSocket('ws://localhost:31375');
let sent = false;

socket.addEventListener('open', () => {
  for (const item of items) {
    socket.send(`give ${item.item_nbt}`);
  }
  sent = true;
  console.log(`Sent ${items.length} item requests to CodeClient. Check your inventory in DF dev mode.`);
  setTimeout(() => socket.close(), 1000);
});

socket.addEventListener('message', event => {
  const response = String(event.data);
  if (response === 'not creative mode' || response === 'unauthed') {
    console.error(`CodeClient rejected the item: ${response}`);
    process.exitCode = 1;
  } else {
    console.log(`CodeClient: ${response}`);
  }
});

socket.addEventListener('error', () => {
  console.error('Cannot connect to CodeClient. Start Minecraft with CodeClient and enable its API setting.');
  process.exitCode = 1;
});

socket.addEventListener('close', () => {
  if (!sent) process.exitCode = 1;
});
