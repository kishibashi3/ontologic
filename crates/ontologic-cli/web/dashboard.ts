interface Source {
  record: string;
  location: string;
}

interface Item {
  id: string | number;
  sources: Source[];
}

interface WorkItem extends Item {
  kind: string;
  title: Item[];
  assignee: Item[];
  due: Item[];
}

interface Decision extends Item {
  title: Item[];
  decided_by: Item[];
  date: Item[];
}

interface Dashboard {
  version: number | null;
  types: { class: string; count: number; members: Item[] }[];
  proposals: Item[];
  problems: Item[];
  work_items: WorkItem[];
  decisions: Decision[];
}

function renderItems(items: Item[]): HTMLUListElement {
  const list = document.createElement("ul");
  for (const item of items) {
    const row = document.createElement("li");
    row.textContent = String(item.id);
    const sources = document.createElement("ul");
    for (const source of item.sources) {
      const entry = document.createElement("li");
      const link = document.createElement("a");
      link.href = "/records/" + encodeURIComponent(source.record);
      link.textContent = source.record;
      entry.append(link, " ・ " + source.location);
      sources.append(entry);
    }
    if (item.sources.length) row.append(sources);
    else row.append(" ・ 記録なし");
    list.append(row);
  }
  return list;
}

function group(label: string, count: number, items: Item[]): HTMLElement {
  const details = document.createElement("details");
  const summary = document.createElement("summary");
  summary.textContent = label + "（" + count + "件）";
  details.append(summary);
  details.addEventListener("toggle", () => {
    if (details.open && items.length && details.childElementCount === 1) {
      details.append(renderItems(items));
    }
  });
  return details;
}

function renderWorkItems(items: WorkItem[]): HTMLElement {
  const section = document.createElement("section");
  const heading = document.createElement("h2");
  heading.textContent = "課題・宿題";
  section.append(heading);
  if (!items.length) {
    const empty = document.createElement("p");
    empty.textContent = "確定した課題・宿題はありません。";
    section.append(empty);
  }
  for (const item of items) {
    section.append(renderFields(
      item.kind + " ・ " + itemTitle(item),
      [
        ["種類の出典", [item]],
        ["内容", item.title],
        ["担当", item.assignee],
        ["期限", item.due],
      ],
    ));
  }
  return section;
}

function itemTitle(item: WorkItem | Decision): string {
  return item.title.map(({ id }) => id).join(" / ") || String(item.id);
}

function renderFields(label: string, entries: [string, Item[]][]): HTMLElement {
  const details = document.createElement("details");
  const summary = document.createElement("summary");
  summary.textContent = label;
  details.append(summary);
  details.addEventListener("toggle", () => {
    if (!details.open || details.childElementCount > 1) return;
    const fields = document.createElement("dl");
    for (const [label, values] of entries) {
      const term = document.createElement("dt");
      term.textContent = label;
      const definition = document.createElement("dd");
      if (values.length) definition.append(renderItems(values));
      else definition.textContent = "記録なし";
      fields.append(term, definition);
    }
    details.append(fields);
  });
  return details;
}

function renderDecisions(items: Decision[]): HTMLElement {
  const section = document.createElement("section");
  const heading = document.createElement("h2");
  heading.textContent = "決定事項";
  section.append(heading);
  if (!items.length) {
    const empty = document.createElement("p");
    empty.textContent = "確定した決定事項はありません。";
    section.append(empty);
  }
  for (const item of items) {
    section.append(renderFields(itemTitle(item), [
      ["決定の出典", [item]],
      ["決定内容", item.title],
      ["日時", item.date],
      ["決めた人", item.decided_by],
    ]));
  }
  return section;
}

function stakeholderTitle(id: Item["id"]): string {
  const value = String(id);
  const parts = /^urn:ontologic:ind:([^:]*):([^:]*)$/.exec(value);
  if (!parts) return value;

  try {
    const namespace = decodeURIComponent(parts[1]);
    const name = decodeURIComponent(parts[2]);
    const escapeComponent = (component: string) => component.replace(/[.\\]/g, "\\$&");
    return escapeComponent(namespace) + "." + escapeComponent(name);
  } catch {
    return value;
  }
}

function renderStakeholders(types: Dashboard["types"]): HTMLElement {
  const section = document.createElement("section");
  const heading = document.createElement("h2");
  heading.textContent = "関係者";
  section.append(heading);

  const groups = [
    ["https://vocab.u-biosis.com/ontologic/pm#Person", "人"],
    ["https://vocab.u-biosis.com/ontologic/pm#Organization", "組織"],
  ];
  for (const [classIri, label] of groups) {
    const groupHeading = document.createElement("h3");
    groupHeading.textContent = label;
    section.append(groupHeading);
    const members = types.find(type => type.class === classIri)?.members ?? [];
    if (!members.length) {
      const empty = document.createElement("p");
      empty.textContent = "確定した個体はありません。";
      section.append(empty);
    }
    for (const member of members) {
      section.append(renderFields(stakeholderTitle(member.id), [["種類の出典", [member]]]));
    }
  }
  return section;
}

async function refresh(): Promise<void> {
  const status = document.querySelector("#empty-state");
  const content = document.querySelector("#dashboard");
  if (!status || !content) return;

  status.textContent = "案件を読み込んでいます。";
  content.replaceChildren();
  try {
    const response = await fetch("/api/dashboard");
    if (response.status === 503) {
      status.textContent = await response.text();
      return;
    }
    if (!response.ok) throw new Error(String(response.status));
    const data: Dashboard = await response.json();
    if (data.version === null) {
      status.textContent = "表示できる案件はまだありません。";
      return;
    }
    status.textContent = "語彙の版 " + data.version;
    content.append(
      group("未確定の提案", data.proposals.length, data.proposals),
      group("未解決の問題", data.problems.length, data.problems),
    );
    content.append(
      renderWorkItems(data.work_items),
      renderDecisions(data.decisions),
      renderStakeholders(data.types),
    );
    const title = document.createElement("h2");
    title.textContent = "型ごとの件数";
    content.append(title);
    if (!data.types.length) {
      const empty = document.createElement("p");
      empty.textContent = "型が確定した個体はありません。";
      content.append(empty);
    }
    for (const type of data.types) {
      content.append(group(type.class, type.count, type.members));
    }
  } catch {
    status.textContent = "案件を読み込めませんでした。再読み込みしてください。";
  }
}

void refresh();
