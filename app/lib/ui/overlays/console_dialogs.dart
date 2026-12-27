import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controls/console_button.dart';
import '../controls/console_icon_button.dart';
import '../controls/console_key.dart';
import '../layout/console_more_below.dart';
import '../layout/console_sections.dart';
import '../layout/console_status_line.dart';
import '../motion.dart';
import '../text/console_fit_text.dart';
import '../text/console_text.dart';
import 'console_more.dart';

/// Standard console dialog: panel surface, title, body and action bar.
/// Dialogs only return decisions or text; callers own validation and actions.
class ConsoleDialog extends StatelessWidget {
  final String title;
  final Widget? content;
  final String? message;
  final List<Widget> actions;
  final double maxWidth;
  final bool scrollable;

  /// Replaces the plain [title] text, for example to add a close control.
  /// [title] is still required as the dialog's accessible name.
  final Widget? titleWidget;
  final EdgeInsets? insetPadding;
  const ConsoleDialog({
    super.key,
    required this.title,
    this.content,
    this.message,
    this.actions = const [],
    this.maxWidth = AppDesign.dialogMaxWidth,
    this.scrollable = true,
    this.titleWidget,
    this.insetPadding,
  }) : assert(content == null || message == null);

  @override
  Widget build(BuildContext context) {
    final heading =
        titleWidget ?? ConsoleText(title, role: ConsoleTextRole.dialogTitle);
    final body =
        content ??
        (message == null
            ? null
            : Text(
                message!,
                style: consoleTextStyle(
                  context,
                  ConsoleTextRole.controlLabel,
                ).copyWith(height: 1.4),
              ));
    return AlertDialog(
      backgroundColor: ConsolePalette.of(context).panel,
      semanticLabel: scrollable ? title : null,
      constraints: BoxConstraints(maxWidth: maxWidth),
      shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
      insetPadding:
          insetPadding ??
          EdgeInsets.symmetric(
            // Large text needs the width of a phone.
            horizontal:
                consoleLargeText(context) &&
                    MediaQuery.sizeOf(context).width < AppDesign.phoneBreakpoint
                ? AppDesign.spaceMd
                : 40,
            vertical: 24,
          ),
      // The title scrolls with the rest, to leave room beside a keyboard.
      title: scrollable ? null : heading,
      content: !scrollable
          ? body == null
                ? null
                : ConsoleMoreBelow(child: body)
          : ConsoleMoreBelow(
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    heading,
                    if (body != null) ...[
                      const SizedBox(height: AppDesign.spaceLg),
                      body,
                    ],
                  ],
                ),
              ),
            ),
      // An empty bar still takes room.
      actions: actions.isEmpty ? null : actions,
      // Keep standard action spacing when the action bar stacks on narrow
      // screens; Material's default overflow spacing is zero.
      actionsOverflowButtonSpacing: AppDesign.spaceSm,
      buttonPadding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
    );
  }
}

/// The first row of a panel that is a dialog: its title, then its keys.
class ConsolePanelTitle extends StatelessWidget {
  final String title;

  /// In place of [title].
  final Widget? child;

  /// A key before the title, such as one that goes back.
  final Widget? leading;

  /// The last key. Closes the dialog when null.
  final Widget? end;

  /// Empty space that [end] has at its right side.
  final double endAir;

  /// Something is read or sent. The line for it lies over the edge of the row,
  /// so nothing moves.
  final bool busy;
  const ConsolePanelTitle(
    this.title, {
    super.key,
    this.child,
    this.leading,
    this.end,
    this.endAir = AppDesign.keyAir,
    this.busy = false,
  });

  @override
  Widget build(BuildContext context) => Stack(
    children: [
      Padding(
        padding: EdgeInsets.fromLTRB(
          AppDesign.spaceMd - (leading == null ? 0 : AppDesign.keyAir),
          AppDesign.spaceXs,
          AppDesign.spaceMd - endAir,
          AppDesign.spaceXs,
        ),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
          child: Row(
            children: [
              ?leading,
              Expanded(
                child:
                    child ??
                    Semantics(
                      header: true,
                      child: ConsoleText(
                        title,
                        role: ConsoleTextRole.sectionTitle,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
              ),
              end ??
                  ConsoleIconButton(
                    label: 'Close',
                    onPressed: () => Navigator.pop(context),
                    child: const Icon(Icons.close),
                  ),
            ],
          ),
        ),
      ),
      Positioned(
        left: 0,
        right: 0,
        bottom: 0,
        child: ConsoleBusyBar(busy: busy),
      ),
    ],
  );
}

/// The title of a panel with the three dots for what is needed rarely there.
/// The key that closes the panel stays the last one.
class ConsolePanelHeading extends StatelessWidget {
  final String title;
  final List<ConsoleMoreAction> more;
  const ConsolePanelHeading(this.title, {super.key, required this.more});

  @override
  Widget build(BuildContext context) => Row(
    children: [
      Expanded(
        child: Semantics(
          header: true,
          child: ConsoleText(
            title,
            role: ConsoleTextRole.sectionTitle,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ),
      ConsoleMoreKey(actions: more),
    ],
  );
}

/// One short text in a panel, such as what went wrong.
class ConsolePanelNote extends StatelessWidget {
  final String text;
  final ConsoleTextTone tone;
  final IconData? icon;

  /// A key behind it.
  final Widget? end;
  const ConsolePanelNote(
    this.text, {
    super.key,
    this.tone = ConsoleTextTone.muted,
    this.icon,
    this.end,
  });

  @override
  Widget build(BuildContext context) => Container(
    constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
    padding: EdgeInsets.fromLTRB(
      AppDesign.spaceMd,
      end == null ? AppDesign.spaceMd : AppDesign.spaceXs,
      AppDesign.spaceMd - (end == null ? 0 : AppDesign.keyAir),
      end == null ? AppDesign.spaceMd : AppDesign.spaceXs,
    ),
    child: Row(
      spacing: AppDesign.spaceSm,
      children: [
        if (icon case final icon?)
          Icon(
            icon,
            size: AppDesign.iconSize,
            color: consoleTextColor(context, tone),
          ),
        Expanded(
          child: Semantics(
            liveRegion: true,
            child: ConsoleText(text, tone: tone),
          ),
        ),
        ?end,
      ],
    ),
  );
}

/// A long list on its surface in a column, with an arrow while there is more
/// of it.
class ConsolePanelList extends StatelessWidget {
  final int itemCount;
  final IndexedWidgetBuilder itemBuilder;
  const ConsolePanelList({
    super.key,
    required this.itemCount,
    required this.itemBuilder,
  });

  @override
  Widget build(BuildContext context) => Expanded(
    child: ConsoleSections(
      children: [
        Expanded(
          child: ConsoleMoreBelow(
            surface: ConsolePalette.of(context).well,
            child: ListView.separated(
              padding: EdgeInsets.zero,
              keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
              itemCount: itemCount,
              separatorBuilder: (_, _) => const ConsoleSectionLine(),
              itemBuilder: itemBuilder,
            ),
          ),
        ),
      ],
    ),
  );
}

/// A dialog that is one flat panel, for lists: the title with a key to close
/// it, then [sections] from edge to edge. A list among them is [Flexible].
class ConsolePanelDialog extends StatelessWidget {
  final String title;
  final List<Widget> sections;
  final double maxWidth;
  const ConsolePanelDialog({
    super.key,
    required this.title,
    required this.sections,
    this.maxWidth = AppDesign.dialogMaxWidth,
  });

  @override
  Widget build(BuildContext context) => ConsolePanelFrame(
    title: title,
    maxWidth: maxWidth,
    child: ConsoleSections(
      children: [ConsolePanelTitle(title), ...sections],
    ),
  );
}

/// The place of a dialog whose [child] is a panel with its own title.
class ConsolePanelFrame extends StatelessWidget {
  final String title;
  final double maxWidth;

  /// Kept while the content changes. Less where the screen is lower, down to
  /// where it scrolls. Null for as high as the content.
  final double? height;

  /// Below this the panel scrolls. For one with more than a list and a key.
  final double leastHeight;
  final Widget child;
  const ConsolePanelFrame({
    super.key,
    required this.title,
    this.maxWidth = AppDesign.dialogMaxWidth,
    this.height,
    this.leastHeight = AppDesign.touchTarget * 6,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => Dialog(
    backgroundColor: ConsolePalette.of(context).panel,
    shape: const RoundedRectangleBorder(borderRadius: ConsoleSections.corners),
    insetPadding: const EdgeInsets.all(AppDesign.spaceLg),
    constraints: BoxConstraints(maxWidth: maxWidth),
    child: Semantics(
      scopesRoute: true,
      namesRoute: true,
      explicitChildNodes: true,
      label: title,
      child: switch (height) {
        null => child,
        final height => LayoutBuilder(
          builder: (context, bounds) => SingleChildScrollView(
            child: SizedBox(
              height: bounds.maxHeight
                  .clamp(leastHeight, math.max(leastHeight, height))
                  .toDouble(),
              child: child,
            ),
          ),
        ),
      },
    ),
  );
}

/// The key of a dialog that leaves it with no result. Not usable while
/// [enabled] is false.
Widget consoleDialogCancel(
  BuildContext context, {
  String label = 'Cancel',
  bool enabled = true,
}) => ConsoleButton(
  label: label,
  size: ConsoleButtonSize.regular,
  onPressed: enabled ? () => Navigator.pop(context) : null,
);

/// Standard Cancel + primary action pair for a [ConsoleDialog]. [canCancel]
/// false disables Cancel while busy. With [danger] the action cannot be undone.
List<Widget> consoleDialogActions(
  BuildContext context, {
  required String confirmLabel,
  required VoidCallback? onConfirm,
  bool canCancel = true,
  bool danger = false,
}) => [
  consoleDialogCancel(context, enabled: canCancel),
  ConsoleButton(
    label: confirmLabel,
    variant: danger
        ? ConsoleButtonVariant.destructive
        : ConsoleButtonVariant.primary,
    size: ConsoleButtonSize.regular,
    onPressed: onConfirm,
  ),
];

/// Shows [builder] without a transition. Dialogs only return decisions or text.
Future<T?> showConsoleDialog<T>(
  BuildContext context, {
  required WidgetBuilder builder,
  bool barrierDismissible = true,
  bool useSafeArea = true,
}) => showDialog<T>(
  context: context,
  animationStyle: AnimationStyle.noAnimation,
  // Escape always cancels, as the back key does. A dialog that must not be
  // lost to a stray tap takes the taps beside it instead.
  barrierDismissible: true,
  useSafeArea: useSafeArea,
  builder: barrierDismissible
      ? builder
      : (context) => GestureDetector(
          behavior: HitTestBehavior.opaque,
          excludeFromSemantics: true,
          onTap: () {},
          child: builder(context),
        ),
);

/// One outcome of [showConsoleChoice].
class ConsoleDialogAction<T> {
  final String label;
  final T value;
  final ConsoleButtonVariant variant;
  const ConsoleDialogAction({
    required this.label,
    required this.value,
    this.variant = ConsoleButtonVariant.secondary,
  });
}

/// Offers two or three outcomes. Cancel returns null.
Future<T?> showConsoleChoice<T>(
  BuildContext context, {
  required String title,
  String? message,
  required List<ConsoleDialogAction<T>> actions,
  String cancelLabel = 'Cancel',
}) => showConsoleDialog<T>(
  context,
  builder: (context) => ConsoleDialog(
    title: title,
    message: message,
    actions: [
      consoleDialogCancel(context, label: cancelLabel),
      for (final action in actions)
        ConsoleButton(
          label: action.label,
          variant: action.variant,
          size: ConsoleButtonSize.regular,
          onPressed: () => Navigator.pop(context, action.value),
        ),
    ],
  ),
);

/// One row of [showConsoleSelection].
class ConsoleSelectionOption<T> {
  final String label;
  final T value;
  final String? detail;
  final IconData? icon;
  final bool enabled;
  const ConsoleSelectionOption({
    required this.label,
    required this.value,
    this.detail,
    this.icon,
    this.enabled = true,
  });
}

/// Picks one of several options. Cancel returns null. [selected] shows a
/// check mark but does not change what a tap returns. [header] stands above the
/// options.
Future<T?> showConsoleSelection<T>(
  BuildContext context, {
  required String title,
  String? message,
  Widget? header,
  required List<ConsoleSelectionOption<T>> options,
  T? selected,
}) => showConsoleDialog<T>(
  context,
  builder: (context) => ConsoleDialog(
    title: title,
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (message != null)
          Padding(
            padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
            child: Text(
              message,
              style: consoleTextStyle(
                context,
                ConsoleTextRole.controlLabel,
              ).copyWith(height: 1.4),
            ),
          ),
        if (header != null)
          Padding(
            padding: const EdgeInsets.only(bottom: AppDesign.spaceLg),
            child: header,
          ),
        for (final (index, option) in options.indexed) ...[
          if (index > 0) const SizedBox(height: AppDesign.spaceSm),
          _SelectionRow<T>(
            option: option,
            selected: selected != null && option.value == selected,
            onTap: () => Navigator.pop(context, option.value),
          ),
        ],
      ],
    ),
    actions: [consoleDialogCancel(context)],
  ),
);

class _SelectionRow<T> extends StatelessWidget {
  final ConsoleSelectionOption<T> option;
  final bool selected;
  final VoidCallback onTap;
  const _SelectionRow({
    required this.option,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final tone = option.enabled
        ? ConsoleTextTone.normal
        : ConsoleTextTone.subtle;
    final p = ConsolePalette.of(context);
    final skin = !option.enabled
        ? RubberKeySkin.off(p).disabled(p)
        : selected
        ? RubberKeySkin.outlined(p)
        : RubberKeySkin.off(p);
    return Semantics(
      button: true,
      enabled: option.enabled,
      selected: selected,
      label: option.label,
      hint: option.detail,
      onTap: option.enabled ? onTap : null,
      excludeSemantics: true,
      child: ConsolePressFeedback(
        enabled: option.enabled,
        child: Material(
          color: skin.fill,
          shape: RoundedRectangleBorder(
            borderRadius: AppDesign.actionCorners,
            side: switch (skin.border) {
              final border? => BorderSide(
                color: border,
                width: skin.borderWidth,
              ),
              null => BorderSide.none,
            },
          ),
          child: InkWell(
            onTap: option.enabled ? onTap : null,
            borderRadius: AppDesign.actionCorners,
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                minHeight: AppDesign.touchTarget,
              ),
              child: Padding(
                padding: AppDesign.controlPadding,
                child: Row(
                  children: [
                    if (option.icon != null) ...[
                      Icon(
                        option.icon,
                        size: AppDesign.iconSize,
                        color: consoleTextColor(context, tone),
                      ),
                      const SizedBox(width: AppDesign.spaceMd),
                    ],
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          ConsoleText(
                            option.label,
                            role: ConsoleTextRole.controlLabel,
                            tone: tone,
                            weight: selected ? FontWeight.w600 : null,
                          ),
                          if (option.detail != null)
                            ConsoleText(
                              option.detail!,
                              role: ConsoleTextRole.body,
                              tone: ConsoleTextTone.muted,
                            ),
                        ],
                      ),
                    ),
                    if (selected) ...[
                      const SizedBox(width: AppDesign.spaceMd),
                      Icon(
                        Icons.check,
                        size: AppDesign.iconSize,
                        color: consoleTextColor(
                          context,
                          ConsoleTextTone.accent,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Collects a decision only. Callers retain captured-target/access validation
/// and perform the action after the dialog closes.
Future<bool> showConsoleConfirmation(
  BuildContext context, {
  required String title,
  required String message,
  required String confirmLabel,
  bool danger = false,
}) async =>
    await showConsoleDialog<bool>(
      context,
      builder: (context) => ConsoleDialog(
        title: title,
        message: message,
        actions: consoleDialogActions(
          context,
          confirmLabel: confirmLabel,
          danger: danger,
          onConfirm: () => Navigator.pop(context, true),
        ),
      ),
    ) ??
    false;

/// Returns the entered text without saving it. A name in [taken], other than
/// [initialValue], is refused in place.
Future<String?> showConsoleNameDialog(
  BuildContext context, {
  required String title,
  required String confirmLabel,
  String initialValue = '',
  String? fieldLabel,
  int? maxLength,
  Iterable<String> taken = const [],
  bool typeOver = false,
}) => showConsoleTextInput(
  context,
  typeOver: typeOver,
  title: title,
  confirmLabel: confirmLabel,
  initialValue: initialValue,
  fieldLabel: fieldLabel,
  maxLength: maxLength,
  validate: (value) {
    final name = value.trim().toLowerCase();
    return name != initialValue.trim().toLowerCase() &&
            taken.any((other) => other.trim().toLowerCase() == name)
        ? 'This name is taken.'
        : null;
  },
);

/// Returns the raw entered text; callers parse and apply it. A non-null
/// [validate] result is shown inline and keeps the dialog open. With
/// [typeOver] the first letter replaces [initialValue].
Future<String?> showConsoleTextInput(
  BuildContext context, {
  required String title,
  required String confirmLabel,
  String initialValue = '',
  String? fieldLabel,
  String? hintText,
  int? maxLength,
  String? Function(String value)? validate,
  bool typeOver = false,
  bool obscure = false,
}) => showConsoleDialog<String>(
  context,
  builder: (context) => _TextInputDialog(
    title: title,
    confirmLabel: confirmLabel,
    initialValue: initialValue,
    fieldLabel: fieldLabel,
    hintText: hintText,
    maxLength: maxLength,
    validate: validate,
    typeOver: typeOver,
    obscure: obscure,
  ),
);

class _TextInputDialog extends StatefulWidget {
  final String title, confirmLabel, initialValue;
  final String? fieldLabel, hintText;
  final int? maxLength;
  final String? Function(String value)? validate;
  final bool typeOver, obscure;
  const _TextInputDialog({
    required this.title,
    required this.confirmLabel,
    required this.initialValue,
    this.fieldLabel,
    this.hintText,
    this.maxLength,
    this.validate,
    required this.typeOver,
    required this.obscure,
  });

  @override
  State<_TextInputDialog> createState() => _TextInputDialogState();
}

class _TextInputDialogState extends State<_TextInputDialog> {
  late final controller = TextEditingController(text: widget.initialValue);
  String? error;

  @override
  void initState() {
    super.initState();
    if (widget.typeOver) {
      controller.selection = TextSelection(
        baseOffset: 0,
        extentOffset: controller.text.length,
      );
    }
  }

  @override
  void dispose() {
    controller.dispose();
    super.dispose();
  }

  void submit() {
    final problem = widget.validate?.call(controller.text);
    if (problem != null) {
      setState(() => error = problem);
      return;
    }
    Navigator.pop(context, controller.text);
  }

  @override
  Widget build(BuildContext context) => ConsoleDialog(
    title: widget.title,
    // The same width whatever is typed.
    content: SizedBox(
      width: AppDesign.dialogMaxWidth,
      child: TextField(
        controller: controller,
        autofocus: true,
        obscureText: widget.obscure,
        maxLength: widget.maxLength,
        decoration: InputDecoration(
          labelText: widget.fieldLabel,
          hintText: widget.hintText,
          // Keeps the room of the error.
          helperText: ' ',
          errorText: error,
        ),
        onChanged: (_) {
          if (error != null) setState(() => error = null);
        },
        // Unlike onSubmitted, keeps the keyboard when the name is refused.
        onEditingComplete: submit,
      ),
    ),
    actions: consoleDialogActions(
      context,
      confirmLabel: widget.confirmLabel,
      onConfirm: submit,
    ),
  );
}
