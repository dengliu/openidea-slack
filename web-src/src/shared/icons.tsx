import type { SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement> & { size?: number };

function Svg({ size = 14, children, ...props }: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      aria-hidden="true"
      {...props}
    >
      {children}
    </svg>
  );
}

export function HashIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M6.2 2.5L4.8 13.5M11.2 2.5L9.8 13.5M2.5 6h11M2.5 10h11" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
    </Svg>
  );
}

export function LockIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="3.5" y="7" width="9" height="6.5" rx="1.4" stroke="currentColor" strokeWidth="1.35" />
      <path d="M5.5 7V5.2a2.5 2.5 0 0 1 5 0V7" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    </Svg>
  );
}

export function ThreadIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.5 3.5h11a1 1 0 0 1 1 1v5.5a1 1 0 0 1-1 1H7l-3 2.5V11H2.5a1 1 0 0 1-1-1V4.5a1 1 0 0 1 1-1Z" stroke="currentColor" strokeWidth="1.35" strokeLinejoin="round" />
      <path d="M4.8 6.5h6.4M4.8 8.7h4.2" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
    </Svg>
  );
}

export function UserIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="5.5" r="2.6" stroke="currentColor" strokeWidth="1.35" />
      <path d="M3 13.25c.7-2.2 2.6-3.25 5-3.25s4.3 1.05 5 3.25" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    </Svg>
  );
}

export function SearchIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="7" cy="7" r="4.5" stroke="currentColor" strokeWidth="1.35" />
      <path d="M10.5 10.5L13.8 13.8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
    </Svg>
  );
}

export function PinIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M5.5 2.5h5l-.6 3.8 1.9 1.9v1.3H8.7v3.8L8 14.5l-.7-1.2V9.5H4.2V8.2l1.9-1.9-.6-3.8Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
    </Svg>
  );
}

export function BellIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 2.2a3.5 3.5 0 0 0-3.5 3.5v2.6L3.2 10.5h9.6l-1.3-2.2V5.7A3.5 3.5 0 0 0 8 2.2Z" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round" />
      <path d="M6.4 12.2a1.6 1.6 0 0 0 3.2 0" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
    </Svg>
  );
}

export function BellOffIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.2 2.2l11.6 11.6" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
      <path d="M6.2 2.8A3.5 3.5 0 0 1 11.5 5.7v2.6l1.3 2.2h-1.9M4.5 6.8v1.5L3.2 10.5h5.6" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" />
      <path d="M6.4 12.2a1.6 1.6 0 0 0 3.2 0" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
    </Svg>
  );
}

export function RefreshIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M13.2 8a5.2 5.2 0 1 1-1.4-3.5L13.5 6" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round" />
      <path d="M13.5 2.8V6h-3.2" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function SplitRightIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" strokeWidth="1.3" />
      <path d="M8.5 2.5v11" stroke="currentColor" strokeWidth="1.3" />
    </Svg>
  );
}

export function SettingsIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="2.2" stroke="currentColor" strokeWidth="1.3" />
      <path d="M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.1 1.1M11.3 11.3l1.1 1.1M12.4 3.6l-1.1 1.1M4.7 11.3l-1.1 1.1" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
    </Svg>
  );
}

export function SparkIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 1.8l1.4 4.2 4.2 1.4-4.2 1.4L8 13l-1.4-4.2-4.2-1.4 4.2-1.4L8 1.8Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
    </Svg>
  );
}

export function CodeIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M5.5 4.2L2.2 8l3.3 3.8M10.5 4.2L13.8 8l-3.3 3.8M9 3L7 13" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function DiffIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M5 3.5v5M2.5 6h5M8.5 10.5h5M11 8v5" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    </Svg>
  );
}

export function ExternalLinkIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M9.5 2.5h4v4M13.5 2.5L7.5 8.5" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round" />
      <path d="M12 9v3.2a1.3 1.3 0 0 1-1.3 1.3H3.8A1.3 1.3 0 0 1 2.5 12.2V5.3A1.3 1.3 0 0 1 3.8 4H7" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
    </Svg>
  );
}

export function SendIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.2 8l11.6-5.2-3 10.4-2.6-3.7L2.2 8Z" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round" />
      <path d="M13.8 2.8L8.2 9.5" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
    </Svg>
  );
}

export function ChevronIcon({ expanded, ...props }: IconProps & { expanded: boolean }) {
  return (
    <Svg {...props} style={{ transform: expanded ? "rotate(90deg)" : "none", transition: "transform 120ms ease" }}>
      <path d="M6 3.5L10.5 8 6 12.5" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function CloseIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
    </Svg>
  );
}

export function BoltIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M9 1.8L3.8 8.8h4L7 14.2l5.2-7h-4L9 1.8Z" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round" />
    </Svg>
  );
}

export function MoreIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="3.5" cy="8" r="1.2" fill="currentColor" />
      <circle cx="8" cy="8" r="1.2" fill="currentColor" />
      <circle cx="12.5" cy="8" r="1.2" fill="currentColor" />
    </Svg>
  );
}

export function StarIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 2.2l1.8 3.6 4 .6-2.9 2.8.7 4L8 11.3 4.4 13.2l.7-4-2.9-2.8 4-.6L8 2.2Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
    </Svg>
  );
}

export function FolderIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h3l1.3 1.5h4.7A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5v-7Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
    </Svg>
  );
}

export function UsersGroupIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="6" cy="5.5" r="2.2" stroke="currentColor" strokeWidth="1.25" />
      <path d="M2.2 12.8c.5-1.9 1.9-2.8 3.8-2.8s3.3.9 3.8 2.8" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" />
      <circle cx="11.2" cy="6" r="1.7" stroke="currentColor" strokeWidth="1.2" />
      <path d="M10.5 10.2c1.4.2 2.5 1 2.9 2.4" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
    </Svg>
  );
}

export function GlobeIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="5.5" stroke="currentColor" strokeWidth="1.25" />
      <path d="M2.8 8h10.4M8 2.5c1.7 1.6 1.7 9.4 0 11M8 2.5c-1.7 1.6-1.7 9.4 0 11" stroke="currentColor" strokeWidth="1.15" />
    </Svg>
  );
}

export function CheckIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M3 8.3l3.2 3.2L13 4.5" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function PlusIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 3v10M3 8h10" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
    </Svg>
  );
}

export function TrashIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M3.5 4.5h9M6 4.5V3h4v1.5M4.8 4.5l.6 8.3a1 1 0 0 0 1 .9h3.2a1 1 0 0 0 1-.9l.6-8.3" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function LinkIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M6.8 9.2l2.4-2.4M5.4 10.6l-1.3 1.3a2.1 2.1 0 0 1-3-3l1.3-1.3m8.2-2.2l1.3-1.3a2.1 2.1 0 0 1 3 3l-1.3 1.3" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
      <path d="M4.2 6.8a2.1 2.1 0 0 1 0-3l1.3-1.3a2.1 2.1 0 0 1 3 0M11.8 9.2a2.1 2.1 0 0 1 0 3l-1.3 1.3a2.1 2.1 0 0 1-3 0" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    </Svg>
  );
}

export function OrderedListIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M6.2 4h7.3M6.2 8h7.3M6.2 12h7.3" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
      <path d="M2.6 4.7V2.8l-.7.5M2 8.9h1.6L2 7.2c.3-.4 1.3-.4 1.5.1M2 11.4c.5-.3 1.5-.1 1.4.5-.1.4-.7.6-1.1.6.6.1 1.2.4 1.1.9-.1.5-1 .6-1.5.3" stroke="currentColor" strokeWidth="1.05" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function BulletListIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M6 4h7.5M6 8h7.5M6 12h7.5" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
      <circle cx="3" cy="4" r="1" fill="currentColor" />
      <circle cx="3" cy="8" r="1" fill="currentColor" />
      <circle cx="3" cy="12" r="1" fill="currentColor" />
    </Svg>
  );
}

export function QuoteIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.8 3.2v9.6" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
      <path d="M6 4.5h7.2M6 8h6M6 11.5h7.2" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    </Svg>
  );
}

export function CodeBlockIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.2" y="2.5" width="11.6" height="11" rx="1.6" stroke="currentColor" strokeWidth="1.25" />
      <path d="M6.4 6L4.6 8l1.8 2M9.6 6L11.4 8l-1.8 2" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function DividerIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.5 8h11" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
      <path d="M5 4h6M5 12h6" stroke="currentColor" strokeWidth="1.15" strokeLinecap="round" opacity="0.55" />
    </Svg>
  );
}

export function SmileIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="5.7" stroke="currentColor" strokeWidth="1.3" />
      <circle cx="6" cy="6.7" r="0.85" fill="currentColor" />
      <circle cx="10" cy="6.7" r="0.85" fill="currentColor" />
      <path d="M5.4 9.6a3 3 0 0 0 5.2 0" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" />
    </Svg>
  );
}

export function AtIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="2.5" stroke="currentColor" strokeWidth="1.3" />
      <path d="M10.5 8v.9a1.6 1.6 0 0 0 3.2 0V8a5.7 5.7 0 1 0-2 4.3" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
    </Svg>
  );
}

export function ParagraphIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8.5 13V3.2H6a2.6 2.6 0 0 0 0 5.2h2.5M11.2 13V3.2M8.5 3.2h4" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}
