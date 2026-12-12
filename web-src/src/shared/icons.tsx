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
      <path
        fillRule="evenodd"
        clipRule="evenodd"
        d="M3.22655 4.36961C2.92233 4.76924 2.66735 5.20781 2.47037 5.67626L3.30992 7.0943C3.6406 7.65283 3.6406 8.34718 3.30992 8.9057L2.47037 10.3237C2.66736 10.7922 2.92233 11.2308 3.22656 11.6304L4.87261 11.6124C5.52165 11.6053 6.12297 11.9524 6.44133 12.5181L7.24899 13.953C7.49593 13.984 7.74792 14 8.00408 14C8.2602 14 8.51214 13.984 8.75904 13.9531L9.56671 12.5181C9.88507 11.9524 10.4864 11.6053 11.1354 11.6124L12.7816 11.6304C13.0858 11.2308 13.3408 10.7923 13.5377 10.3239L12.6981 8.9057C12.3674 8.34718 12.3674 7.65283 12.6981 7.0943L13.5377 5.67613C13.3408 5.20773 13.0858 4.76921 12.7816 4.36961L11.1354 4.38764C10.4864 4.39475 9.88507 4.04758 9.56671 3.48194L8.75904 2.04693C8.51214 2.01599 8.2602 2 8.00408 2C7.74792 2 7.49594 2.016 7.24899 2.04695L6.44133 3.48194C6.12297 4.04758 5.52165 4.39475 4.87261 4.38764L3.22655 4.36961ZM10.655 8.00001C10.655 9.46412 9.46811 10.651 8.004 10.651C6.5399 10.651 5.353 9.46412 5.353 8.00001C5.353 6.53591 6.5399 5.34902 8.004 5.34902C9.46811 5.34902 10.655 6.53591 10.655 8.00001ZM4.88356 3.3877C5.16752 3.39081 5.4306 3.23892 5.56988 2.99146L6.43817 1.44875C6.54914 1.25159 6.7401 1.1101 6.96387 1.07676C7.30327 1.0262 7.65062 1 8.00408 1C8.3575 1 8.7048 1.02619 9.04414 1.07674C9.26792 1.11007 9.45889 1.25157 9.56986 1.44873L10.4382 2.99146C10.5774 3.23892 10.8405 3.39081 11.1245 3.3877L12.8938 3.36832C13.1196 3.36585 13.3372 3.46012 13.4781 3.63661C13.9099 4.17766 14.2632 4.78416 14.5207 5.43884C14.6034 5.6491 14.5763 5.88489 14.4612 6.07931L13.5586 7.60376C13.4139 7.84811 13.4139 8.15189 13.5586 8.39625L14.4612 9.92069C14.5763 10.1151 14.6034 10.3509 14.5207 10.5612C14.2632 11.2158 13.9099 11.8223 13.4781 12.3634C13.3372 12.5399 13.1196 12.6342 12.8938 12.6317L11.1245 12.6123C10.8405 12.6092 10.5774 12.7611 10.4382 13.0085L9.56986 14.5513C9.45889 14.7484 9.26792 14.8899 9.04414 14.9233C8.7048 14.9738 8.3575 15 8.00408 15C7.65062 15 7.30327 14.9738 6.96387 14.9232C6.7401 14.8899 6.54914 14.7484 6.43817 14.5512L5.56988 13.0085C5.4306 12.7611 5.16752 12.6092 4.88356 12.6123L3.1144 12.6317C2.8886 12.6342 2.67096 12.5399 2.5301 12.3634C2.09822 11.8223 1.74489 11.2158 1.48738 10.561C1.40469 10.3508 1.43184 10.115 1.54695 9.92057L2.44942 8.39625C2.5941 8.15189 2.5941 7.84811 2.44942 7.60376L1.54695 6.07944C1.43184 5.88502 1.40469 5.64924 1.48738 5.43898C1.74489 4.78425 2.09822 4.1777 2.53009 3.63661C2.67096 3.46012 2.8886 3.36585 3.1144 3.36832L4.88356 3.3877ZM9.655 8.00001C9.655 8.91183 8.91582 9.65101 8.004 9.65101C7.09218 9.65101 6.353 8.91183 6.353 8.00001C6.353 7.08819 7.09218 6.34902 8.004 6.34902C8.91582 6.34902 9.655 7.08819 9.655 8.00001Z"
        fill="currentColor"
      />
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

export function ChecklistIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M7.5 4.2h6M7.5 8h6M7.5 11.8h6" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
      <path d="M2.3 4.3l1.1 1.1 2-2.1" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" />
      <rect x="2.4" y="9.8" width="3" height="3" rx="0.6" stroke="currentColor" strokeWidth="1.2" />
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

export function AddReactionIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M13.5 8.5A5.5 5.5 0 1 1 7.5 2.5" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
      <circle cx="6.2" cy="6.8" r="0.8" fill="currentColor" />
      <circle cx="9.8" cy="6.8" r="0.8" fill="currentColor" />
      <path d="M5.6 9.6a2.9 2.9 0 0 0 4.8 0" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" />
      <path d="M12.2 2v4M10.2 4h4" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
    </Svg>
  );
}

export function MoreVerticalIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="3.5" r="1.2" fill="currentColor" />
      <circle cx="8" cy="8" r="1.2" fill="currentColor" />
      <circle cx="8" cy="12.5" r="1.2" fill="currentColor" />
    </Svg>
  );
}

export function PencilIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M11.3 2.3a1.4 1.4 0 0 1 2 2L5.6 12l-3.1.8.8-3.1 8-7.4Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
      <path d="M9.8 3.8l2.4 2.4" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
    </Svg>
  );
}

export function CopyTextIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M3.2 3.8h9.6M8 3.8v9.2M5.8 13h4.4" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    </Svg>
  );
}

export function CanvasIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.2" y="2.2" width="11.6" height="11.6" rx="2.2" stroke="currentColor" strokeWidth="1.3" />
      <path d="M5 5.6h6M5 8.2h6M5 10.8h3.6" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" />
    </Svg>
  );
}

export function FileDocIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M4 2.2h5.2L12.8 5.8v8a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V3.2a1 1 0 0 1 1-1Z" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round" />
      <path d="M9 2.3v3.7h3.7M5.3 8.4h5.4M5.3 11h3.6" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function ImageFileIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.2" y="2.8" width="11.6" height="10.4" rx="1.6" stroke="currentColor" strokeWidth="1.3" />
      <circle cx="5.8" cy="6.2" r="1.1" fill="currentColor" />
      <path d="M3.2 11.4l3-3.1 2.2 2.2 1.8-1.9 2.6 2.8" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function StarFilledIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M8 2.2l1.8 3.6 4 .6-2.9 2.8.7 4L8 11.3 4.4 13.2l.7-4-2.9-2.8 4-.6L8 2.2Z" fill="currentColor" stroke="currentColor" strokeWidth="1.1" strokeLinejoin="round" />
    </Svg>
  );
}

export function FilterLinesIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.5 4.2h11M4.5 8h7M6.5 11.8h3" stroke="currentColor" strokeWidth="1.45" strokeLinecap="round" />
    </Svg>
  );
}

export function SlidersIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.5 4.8h11M2.5 11.2h11" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
      <circle cx="6" cy="4.8" r="1.7" fill="var(--bg, #fff)" stroke="currentColor" strokeWidth="1.3" />
      <circle cx="10.2" cy="11.2" r="1.7" fill="var(--bg, #fff)" stroke="currentColor" strokeWidth="1.3" />
    </Svg>
  );
}

export function ChevronDownIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M3.8 6l4.2 4.2L12.2 6" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function ListFileIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.2" y="2.5" width="11.6" height="11" rx="1.8" stroke="currentColor" strokeWidth="1.25" />
      <path d="M5.2 5.6h5.6M5.2 8.2h5.6M5.2 10.8h4" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
    </Svg>
  );
}

export function SpreadsheetIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.2" y="2.5" width="11.6" height="11" rx="1.6" stroke="currentColor" strokeWidth="1.25" />
      <path d="M2.2 6.2h11.6M2.2 9.8h11.6M6.8 6.2v7.3" stroke="currentColor" strokeWidth="1.15" />
    </Svg>
  );
}

export function PresentationIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2.2" y="3" width="11.6" height="8.2" rx="1.4" stroke="currentColor" strokeWidth="1.25" />
      <path d="M8 11.2v2.4M5.4 13.6h5.2" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" />
    </Svg>
  );
}

export function PdfFileIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M4 2.2h5.2L12.8 5.8v8a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V3.2a1 1 0 0 1 1-1Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
      <path d="M6.2 11.5l1.8-4.8 1.8 4.8M6.8 10h2.4" stroke="currentColor" strokeWidth="1.15" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function GaugeIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="5.6" stroke="currentColor" strokeWidth="1.25" />
      <path d="M8 8l3-2.4" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
      <circle cx="8" cy="8" r="0.9" fill="currentColor" />
    </Svg>
  );
}

export function AudioFileIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path d="M2.8 6.4h2.5l3.2-2.6v8.4L5.3 9.6H2.8V6.4Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
      <path d="M10.8 5.6a3.4 3.4 0 0 1 0 4.8M12.6 4a5.6 5.6 0 0 1 0 8" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" />
    </Svg>
  );
}

export function VideoFileIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2" y="3.8" width="8.5" height="8.4" rx="1.5" stroke="currentColor" strokeWidth="1.25" />
      <path d="M10.5 6.8l3.5-2v6.4l-3.5-2V6.8Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
    </Svg>
  );
}

export function MailIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <rect x="2" y="3.2" width="12" height="9.6" rx="1.6" stroke="currentColor" strokeWidth="1.25" />
      <path d="M2.6 4.4L8 8.6l5.4-4.2" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export function CloudDownloadIcon(props: IconProps) {
  return (
    <Svg {...props}>
      <path
        d="M4.6 12.6H3.8a2.3 2.3 0 0 1-.4-4.56A3.6 3.6 0 0 1 10.4 6a2.8 2.8 0 0 1 2.1 5.45c-.3.1-.62.15-.95.15h-.35"
        stroke="currentColor"
        strokeWidth="1.3"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M8 7.6v5.2M5.8 10.8L8 13l2.2-2.2"
        stroke="currentColor"
        strokeWidth="1.35"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </Svg>
  );
}
