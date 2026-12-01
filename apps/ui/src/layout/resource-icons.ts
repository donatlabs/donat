import {
  ActivityIcon,
  ArchiveIcon,
  Building2Icon,
  CreditCardIcon,
  DatabaseIcon,
  FileTextIcon,
  GitPullRequestIcon,
  GlobeIcon,
  HistoryIcon,
  KeyRoundIcon,
  ListChecksIcon,
  LockIcon,
  MailIcon,
  ReceiptIcon,
  RocketIcon,
  ScrollTextIcon,
  TableIcon,
  UsersIcon,
  WalletIcon,
  type LucideIcon,
} from 'lucide-react';

/**
 * The icons a stand may give a sidebar entry, by name (`icon` in a declared
 * resource). A closed set: a declaration names what an entry is, and the
 * panel keeps the drawing — a name it does not know is refused with the
 * declaration, never drawn as nothing.
 */
export const RESOURCE_ICON_NAMES = {
  activity: ActivityIcon,
  archive: ArchiveIcon,
  building: Building2Icon,
  'credit-card': CreditCardIcon,
  database: DatabaseIcon,
  file: FileTextIcon,
  'git-pull-request': GitPullRequestIcon,
  globe: GlobeIcon,
  history: HistoryIcon,
  key: KeyRoundIcon,
  'list-checks': ListChecksIcon,
  lock: LockIcon,
  mail: MailIcon,
  receipt: ReceiptIcon,
  rocket: RocketIcon,
  scroll: ScrollTextIcon,
  table: TableIcon,
  users: UsersIcon,
  wallet: WalletIcon,
} satisfies Record<string, LucideIcon>;

export type ResourceIconName = keyof typeof RESOURCE_ICON_NAMES;

export function isResourceIconName(name: unknown): name is ResourceIconName {
  return typeof name === 'string' && Object.hasOwn(RESOURCE_ICON_NAMES, name);
}
