import type { DuxtBuildContribution } from '@kirchdev/duxt/integration';

type Method = { label: string; command: string };
type Registration = {
  name: string;
  executable: string;
  args: string[];
  clients: Record<string, string>;
};

function registrations({
  name,
  executable,
  args,
  clients
}: Registration): Method[] {
  if (
    typeof name !== 'string' ||
    !/^\w[\w-]*$/.test(name) ||
    !executable ||
    !Array.isArray(args)
  ) {
    throw new Error('Invalid MCP server in setup.json');
  }
  const launch = [executable, ...args]
    .map((word) => {
      if (typeof word !== 'string' || /[\r\n\0]/.test(word)) {
        throw new Error('Invalid MCP argument in setup.json');
      }
      return /^[\w@./:+-]+$/.test(word)
        ? word
        : "'" + word.replaceAll("'", "'\\''") + "'";
    })
    .join(' ');
  const supported = new Map([
    [
      'claude',
      { label: 'Claude Code', command: `claude mcp add ${name} -- ${launch}` }
    ],
    ['codex', { label: 'Codex', command: `codex mcp add ${name} -- ${launch}` }]
  ]);
  return Object.entries(clients).map(([client, verified]) => {
    const registration = supported.get(client);
    if (!registration || registration.command !== verified) {
      throw new Error(
        `Unverified MCP registration for ${client} in setup.json`
      );
    }
    return registration;
  });
}

function tabs(methods: Method[]) {
  if (!Array.isArray(methods) || !methods.length)
    throw new Error('Missing install methods in setup.json');
  const fences = methods.map(({ label, command }) => {
    if (
      typeof label !== 'string' ||
      !label.trim() ||
      label.trim() !== label ||
      /[\r\n[\]]/.test(label) ||
      typeof command !== 'string' ||
      !command ||
      command.trim() !== command ||
      /[\t\r\0]|^\s*`{3}/m.test(command)
    ) {
      throw new Error('Invalid command or tab label in setup.json');
    }
    return `\`\`\`bash [${label}]\n${command}\n\`\`\``;
  });
  return `::code-group\n${fences.join('\n\n')}\n::\n`;
}

export default {
  sectionTypes: {
    setup: {
      versioning: 'per-version',
      localisation: 'original',
      artefact: 'required',
      parse(input) {
        const { install, mcp } = JSON.parse(input.text());
        const pages = [
          { file: 'index.md', body: '# Install\n\n' + tabs(install) }
        ];
        const commands = mcp ? registrations(mcp) : [];
        if (commands.length) {
          pages.push({
            file: 'mcp.md',
            body:
              '# MCP setup\n\nRegister the server with your client.\n\n' +
              tabs(commands)
          });
        }
        return pages;
      }
    }
  }
} satisfies DuxtBuildContribution;
