// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { Checkbox as BaseCheckbox } from "@base-ui/react/checkbox";
import { Dialog as BaseDialog } from "@base-ui/react/dialog";
import { Select as BaseSelect } from "@base-ui/react/select";
import { Tooltip } from "@base-ui/react/tooltip";
import { type ComponentProps, type ReactElement, type ReactNode, useId, useRef, useState } from "react";
import { keyText } from "@/lib/system";
import { Icon, type IconName } from "./icons";

export const cx = (...c: (string | false | null | undefined)[]) => c.filter(Boolean).join(" ");

type Look = "solid" | "plain" | "quiet" | "danger";
const looks: Record<Look, string> = {
  solid: "forced-colors:border bg-water text-on-water hover:bg-water-deep font-semibold",
  plain: "border border-edge bg-sheet hover:bg-hover",
  quiet: "hover:bg-hover",
  danger: "border border-buoy text-buoy hover:bg-buoy-bed font-semibold",
};

export function Button({
  look = "plain",
  icon,
  busy,
  className,
  children,
  ...rest
}: ComponentProps<"button"> & { look?: Look; icon?: IconName; busy?: boolean }) {
  return (
    <button
      type="button"
      aria-busy={busy || undefined}
      {...rest}
      disabled={rest.disabled || busy}
      className={cx(
        "inline-flex h-7 shrink-0 items-center justify-center gap-1.5 whitespace-nowrap rounded-[5px] px-2.5 disabled:opacity-50",
        looks[look],
        className,
      )}
    >
      {icon && <Icon name={icon} />}
      {children}
    </button>
  );
}

/** A tooltip that names the action and its shortcut. */
export function Tip({ label, keys, children }: { label: string; keys?: string; children: ReactElement }) {
  return (
    <Tooltip.Root>
      <Tooltip.Trigger render={children} />
      <Tooltip.Portal>
        <Tooltip.Positioner sideOffset={6} className="z-50">
          <Tooltip.Popup className="float small flex items-center gap-2 rounded-[5px] px-2 py-1">
            {label}
            {keys && <Keys text={keys} />}
          </Tooltip.Popup>
        </Tooltip.Positioner>
      </Tooltip.Portal>
    </Tooltip.Root>
  );
}

export function IconButton({
  icon,
  label,
  keys,
  className,
  pressed,
  ...rest
}: ComponentProps<"button"> & { icon: IconName; label: string; keys?: string; pressed?: boolean }) {
  return (
    <Tip label={label} keys={keys}>
      <button
        type="button"
        aria-label={label}
        aria-pressed={pressed}
        {...rest}
        className={cx(
          "inline-flex size-7 shrink-0 items-center justify-center rounded-[5px] text-soft hover:bg-hover hover:text-ink disabled:opacity-40 disabled:hover:bg-transparent",
          pressed && "bg-picked-dim text-ink",
          className,
        )}
      >
        <Icon name={icon} />
      </button>
    </Tip>
  );
}

export function Keys({ text }: { text: string }) {
  return <kbd className="small rounded-[3px] border border-line bg-deck px-1 text-soft">{keyText(text)}</kbd>;
}

export const inputClass =
  "h-8 w-full min-w-0 rounded-[5px] border border-edge bg-sheet px-2.5 aria-invalid:border-buoy disabled:opacity-60";

export function Field({
  label,
  hint,
  error,
  children,
  className,
}: {
  label: string;
  hint?: ReactNode;
  error?: string | null;
  className?: string;
  children: (p: { id: string; "aria-describedby"?: string; "aria-invalid"?: boolean }) => ReactNode;
}) {
  const id = useId();
  const note = error ?? hint;
  return (
    <div className={cx("flex min-w-0 flex-col gap-1", className)}>
      <label htmlFor={id} className="font-medium">
        {label}
      </label>
      {children({ id, "aria-describedby": note ? `${id}-n` : undefined, "aria-invalid": error ? true : undefined })}
      {note && (
        <p id={`${id}-n`} className={cx("small", error ? "text-buoy" : "text-soft")}>
          {note}
        </p>
      )}
    </div>
  );
}

export function TextField({
  label,
  hint,
  error,
  value,
  onValue,
  className,
  end,
  autoFocus,
  ...rest
}: Omit<ComponentProps<"input">, "value"> & {
  label: string;
  hint?: ReactNode;
  error?: string | null;
  value: string;
  onValue: (v: string) => void;
  end?: ReactNode;
}) {
  return (
    <Field label={label} hint={hint} error={error} className={className}>
      {(p) => (
        <div className="flex gap-1.5">
          <input
            {...p}
            {...rest}
            // biome-ignore lint/a11y/noAutofocus: only where a form was just asked for
            autoFocus={autoFocus}
            data-first={autoFocus || undefined}
            value={value}
            onChange={(e) => onValue(e.target.value)}
            spellCheck={false}
            autoComplete="off"
            className={inputClass}
          />
          {end}
        </div>
      )}
    </Field>
  );
}

export function SecretField(props: Omit<Parameters<typeof TextField>[0], "type" | "end">) {
  const [shown, setShown] = useState(false);
  return (
    <TextField
      {...props}
      type={shown ? "text" : "password"}
      end={
        <IconButton
          icon="eye"
          label={shown ? "Hide" : "Show"}
          pressed={shown}
          onClick={() => setShown(!shown)}
          className="size-8"
        />
      }
    />
  );
}

const boxClass =
  "flex size-4 shrink-0 items-center justify-center rounded-[3px] border border-edge bg-sheet data-checked:border-water data-checked:bg-water data-checked:text-on-water data-disabled:opacity-50";

/** A box without words beside it, for grids. */
export function BareCheck({ label, checked, onChange }: { label: string; checked: boolean; onChange: () => void }) {
  return (
    <BaseCheckbox.Root aria-label={label} checked={checked} onCheckedChange={onChange} className={boxClass}>
      <BaseCheckbox.Indicator>
        <Icon name="check" size={12} strokeWidth={2.4} />
      </BaseCheckbox.Indicator>
    </BaseCheckbox.Root>
  );
}

export function Check({
  checked,
  onChange,
  children,
  hint,
  disabled,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  children: ReactNode;
  hint?: ReactNode;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <div className="flex gap-2">
      <BaseCheckbox.Root
        checked={checked}
        onCheckedChange={(v) => onChange(v)}
        disabled={disabled}
        aria-labelledby={id}
        aria-describedby={hint ? `${id}-h` : undefined}
        className={cx("mt-0.5", boxClass)}
      >
        <BaseCheckbox.Indicator>
          <Icon name="check" size={12} strokeWidth={2.4} />
        </BaseCheckbox.Indicator>
      </BaseCheckbox.Root>
      <div>
        {/* biome-ignore lint/a11y/noStaticElementInteractions: clicking the words is a mouse shortcut; the box itself takes the keyboard */}
        {/* biome-ignore lint/a11y/useKeyWithClickEvents: see above */}
        <span id={id} onClick={() => !disabled && onChange(!checked)}>
          {children}
        </span>
        {hint && (
          <p id={`${id}-h`} className="small text-soft">
            {hint}
          </p>
        )}
      </div>
    </div>
  );
}

export interface Option<T extends string> {
  value: T;
  label: string;
  hint?: string;
}

export function Choice<T extends string>({
  label,
  hideLabel,
  value,
  options,
  onValue,
  hint,
  className,
  disabled,
}: {
  disabled?: boolean;
  label: string;
  hideLabel?: boolean;
  value: T;
  options: Option<T>[];
  onValue: (v: T) => void;
  hint?: ReactNode;
  className?: string;
}) {
  const id = useId();
  return (
    <div className={cx("flex min-w-0 flex-col gap-1", className)}>
      <span id={id} className={hideLabel ? "sr-only" : "font-medium"}>
        {label}
      </span>
      <BaseSelect.Root
        items={options}
        disabled={disabled}
        value={value}
        onValueChange={(v) => v !== null && onValue(v as T)}
      >
        <BaseSelect.Trigger
          aria-labelledby={id}
          className="flex h-8 w-full items-center justify-between gap-2 rounded-[5px] border border-edge bg-sheet px-2.5 text-left hover:bg-hover data-disabled:opacity-45 data-disabled:hover:bg-sheet"
        >
          <BaseSelect.Value className="truncate" />
          <Icon name="chevronDown" size={14} className="shrink-0 text-soft" />
        </BaseSelect.Trigger>
        <BaseSelect.Portal>
          <BaseSelect.Positioner className="z-50" sideOffset={4} alignItemWithTrigger={false}>
            <BaseSelect.Popup className="float max-h-80 min-w-(--anchor-width) overflow-auto rounded-[7px] p-1 outline-none">
              {options.map((o) => (
                <BaseSelect.Item
                  key={o.value}
                  value={o.value}
                  className="grid grid-cols-[16px_1fr] items-center gap-x-2 rounded-[4px] px-2 py-1 outline-none data-highlighted:bg-picked"
                >
                  <BaseSelect.ItemIndicator className="col-start-1">
                    <Icon name="check" size={14} />
                  </BaseSelect.ItemIndicator>
                  <BaseSelect.ItemText className="col-start-2">{o.label}</BaseSelect.ItemText>
                  {o.hint && <span className="small col-start-2 text-soft">{o.hint}</span>}
                </BaseSelect.Item>
              ))}
            </BaseSelect.Popup>
          </BaseSelect.Positioner>
        </BaseSelect.Portal>
      </BaseSelect.Root>
      {hint && <p className="small text-soft">{hint}</p>}
    </div>
  );
}

/** A row of choices that are all visible at once. */
export function Segments<T extends string>({
  label,
  value,
  options,
  onValue,
}: {
  label: string;
  value: T;
  options: Option<T>[];
  onValue: (v: T) => void;
}) {
  const name = useId();
  return (
    <fieldset className="inline-flex self-start rounded-[6px] border border-edge bg-sheet p-0.5">
      <legend className="sr-only">{label}</legend>
      {options.map((o) => (
        <label
          key={o.value}
          className="relative flex h-6.5 items-center rounded-[4px] px-2.5 hover:bg-hover has-checked:bg-picked has-checked:font-semibold has-focus-visible:outline-2 has-focus-visible:outline-water"
        >
          <input
            type="radio"
            name={name}
            checked={o.value === value}
            onChange={() => onValue(o.value)}
            className="absolute inset-0 opacity-0"
          />
          {o.label}
        </label>
      ))}
    </fieldset>
  );
}

export function Dialog({
  title,
  onClose,
  width = 480,
  children,
  footer,
  description,
  tall,
}: {
  title: string;
  onClose: () => void;
  width?: number;
  description?: ReactNode;
  children?: ReactNode;
  footer?: ReactNode;
  tall?: boolean;
}) {
  const popup = useRef<HTMLDivElement>(null);
  return (
    <BaseDialog.Root open onOpenChange={(open) => !open && onClose()}>
      <BaseDialog.Portal>
        <BaseDialog.Backdrop className="scrim fixed inset-0 top-9 z-40" />
        <BaseDialog.Viewport className="fixed inset-0 top-9 z-40 flex items-center justify-center p-5">
          <BaseDialog.Popup
            ref={popup}
            // The field that was marked, or the dialog itself; never the Close button.
            initialFocus={() => popup.current?.querySelector<HTMLElement>("[data-first]") ?? popup.current}
            className={cx("float flex max-h-full w-full flex-col rounded-[10px] outline-none", tall && "h-full")}
            style={{ maxWidth: width }}
          >
            <div className="flex items-start justify-between gap-4 px-5 pt-4 pb-2">
              <BaseDialog.Title className="title readable break-words">{title}</BaseDialog.Title>
              <BaseDialog.Close
                aria-label="Close"
                className="-mr-2 inline-flex size-7 shrink-0 items-center justify-center rounded-[5px] text-soft hover:bg-hover hover:text-ink"
              >
                <Icon name="close" />
              </BaseDialog.Close>
            </div>
            <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-auto px-5 pb-5">
              {description && (
                <BaseDialog.Description render={<div />} className="readable max-w-[68ch] text-soft">
                  {description}
                </BaseDialog.Description>
              )}
              {children}
            </div>
            {footer && (
              <div className="flex flex-wrap items-center justify-end gap-2 border-line border-t px-5 py-3">
                {footer}
              </div>
            )}
          </BaseDialog.Popup>
        </BaseDialog.Viewport>
      </BaseDialog.Portal>
    </BaseDialog.Root>
  );
}

export function Notice({
  tone,
  children,
  icon,
}: {
  tone: "flag" | "buoy" | "plain";
  children: ReactNode;
  icon?: IconName;
}) {
  const look = { flag: "bg-flag-bed", buoy: "bg-buoy-bed", plain: "bg-deck" }[tone];
  const color = { flag: "text-flag", buoy: "text-buoy", plain: "text-soft" }[tone];
  return (
    <div
      className={cx("readable flex gap-2.5 rounded-[6px] px-3 py-2.5", look)}
      role={tone === "buoy" ? "alert" : undefined}
    >
      <Icon name={icon ?? "warning"} className={cx("mt-0.5 shrink-0", color)} />
      <div className="min-w-0 flex-1 break-words">{children}</div>
    </div>
  );
}

export const menuPopup = "float min-w-52 rounded-[8px] p-1 outline-none";
export const menuItem =
  "flex h-7 items-center gap-2 rounded-[4px] px-2 outline-none data-highlighted:bg-picked data-disabled:opacity-45";
export const menuLine = "mx-1 my-1 h-px bg-line";
