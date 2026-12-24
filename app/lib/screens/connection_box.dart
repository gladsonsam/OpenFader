import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../core/join_link.dart';
import '../core/mixer_type.dart';
import '../mixer/components/bar_status.dart' show BarProgressLine;
import '../ui/console.dart';

/// The numbers of the page, for a phone and for a large window.
enum ConnectionSizes {
  usual(
    logo: 50,
    brand: 34,
    brandGap: 16,
    below: 36,
    title: 21,
    detail: 17,
    side: 20,
    row: 20,
    width: 560,
    button: ConsoleButtonSize.large,
  ),
  wide(
    logo: 76,
    brand: 48,
    brandGap: 24,
    below: 56,
    title: 27,
    detail: 23,
    side: 28,
    row: 24,
    width: 680,
    button: ConsoleButtonSize.hero,
  );

  final double logo, brand, brandGap, below, title, detail, side, row, width;
  final ConsoleButtonSize button;
  const ConnectionSizes({
    required this.logo,
    required this.brand,
    required this.brandGap,
    required this.below,
    required this.title,
    required this.detail,
    required this.side,
    required this.row,
    required this.width,
    required this.button,
  });

  static ConnectionSizes of(BuildContext context) =>
      MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint
      ? wide
      : usual;
}

/// The mixers that are known or answer, and the two ways to get one.
class ConnectionBox extends StatelessWidget {
  final String title;

  /// Under the rows while there is nothing to choose. Empty for nothing.
  final String empty;
  final List<Widget> rows;
  final VoidCallback? onRefresh, onDiscover, onAdd;

  /// What is needed now and then, at the end of the first row.
  final List<ConsoleMoreAction> more;
  const ConnectionBox({
    super.key,
    required this.title,
    required this.empty,
    required this.rows,
    required this.onRefresh,
    required this.onDiscover,
    required this.onAdd,
    this.more = const [],
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final sizes = ConnectionSizes.of(context);
    final line = Divider(color: p.line, height: 1);
    return Container(
      decoration: BoxDecoration(
        color: p.chip,
        border: Border.all(color: p.lineCtl),
        borderRadius: BorderRadius.circular(AppDesign.panelRadius),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: EdgeInsets.fromLTRB(
              sizes.side,
              AppDesign.spaceMd,
              sizes.side - AppDesign.spaceSm,
              AppDesign.spaceMd,
            ),
            child: Row(
              children: [
                Expanded(
                  child: Semantics(
                    header: true,
                    child: Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: AppDesign.type(
                        sizes.title,
                        weight: FontWeight.w500,
                        color: p.text,
                      ),
                    ),
                  ),
                ),
                ConsoleIconButton(
                  label: 'Refresh',
                  onPressed: onRefresh,
                  child: const Icon(Icons.refresh),
                ),
                ConsoleMoreKey(actions: more),
              ],
            ),
          ),
          line,
          for (final row in rows) ...[row, line],
          if (empty.isNotEmpty) ...[
            Padding(
              padding: EdgeInsets.all(sizes.side),
              child: Semantics(
                liveRegion: true,
                child: Text(
                  empty,
                  style: AppDesign.type(sizes.detail, color: p.mutedText),
                ),
              ),
            ),
            line,
          ],
          Padding(
            padding: EdgeInsets.symmetric(
              horizontal: sizes.side - AppDesign.spaceXs,
              vertical: AppDesign.spaceMd,
            ),
            child: Row(
              spacing: AppDesign.spaceMd,
              children: [
                for (final (label, icon, action) in [
                  ('Discover', DesignSymbol.discover, onDiscover),
                  ('Add manually', DesignSymbol.add, onAdd),
                ])
                  Expanded(
                    child: ConsoleButton(
                      label: label,
                      size: sizes.button,
                      padding: ConsoleButtonPadding.tight,
                      leading: DesignIcon(icon, size: AppDesign.spaceXl),
                      onPressed: action,
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class ConnectionRow extends StatelessWidget {
  final String name, detail;

  /// Null where there is nothing to do.
  final String? action;
  final bool primary;
  final VoidCallback? onAction;
  final String? unavailableReason;

  /// How far it is while it is being connected.
  final ValueListenable<double>? progress;
  const ConnectionRow({
    super.key,
    required this.name,
    required this.detail,
    this.action,
    this.primary = false,
    this.onAction,
    this.unavailableReason,
    this.progress,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final sizes = ConnectionSizes.of(context);
    return Stack(
      children: [
        Padding(
          padding: EdgeInsets.symmetric(
            horizontal: sizes.side,
            vertical: sizes.row,
          ),
          child: Row(
            spacing: AppDesign.spaceMd,
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  spacing: AppDesign.spaceSm,
                  children: [
                    Text(
                      name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: AppDesign.type(
                        sizes.title,
                        weight: FontWeight.w500,
                        color: p.text,
                      ),
                    ),
                    if (detail.isNotEmpty)
                      Text(
                        detail,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: AppDesign.type(sizes.detail, color: p.mutedText),
                      ),
                  ],
                ),
              ),
              if (action case final action?)
                Semantics(
                  hint: name,
                  child: ConsoleReasonTap(
                    reason: onAction == null ? unavailableReason : null,
                    child: ConsoleButton(
                      label: action,
                      variant: primary
                          ? ConsoleButtonVariant.primary
                          : ConsoleButtonVariant.secondary,
                      size: sizes.button,
                      onPressed: onAction,
                    ),
                  ),
                ),
            ],
          ),
        ),
        if (progress case final progress?)
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            child: BarProgressLine(progress),
          ),
      ],
    );
  }
}

bool _validHost(String v) {
  final ip = RegExp(r'^(?:\d{1,3}\.){3}\d{1,3}$').hasMatch(v);
  if (ip) {
    return v.split('.').every((p) {
      final n = int.tryParse(p);
      return n != null && n <= 255;
    });
  }
  return RegExp(r'^[a-zA-Z0-9](?:[a-zA-Z0-9.-]*[a-zA-Z0-9])?$').hasMatch(v);
}

class AddMixerDialog extends StatefulWidget {
  final void Function(String addr, String name, MixerType mixerType) onSubmit;
  final ValueChanged<String>? onConnectServer;
  final String address, name;
  final MixerType mixerType;

  /// Asks for a name to keep it under.
  final bool named;
  const AddMixerDialog({
    super.key,
    required this.onSubmit,
    this.onConnectServer,
    this.address = '',
    this.name = '',
    this.mixerType = MixerType.automatic,
    this.named = true,
  });

  @override
  State<AddMixerDialog> createState() => _AddMixerDialogState();
}

class _AddMixerDialogState extends State<AddMixerDialog> {
  late final _addr = TextEditingController(text: widget.address);
  late final _name = TextEditingController(text: widget.name);
  late MixerType _mixerType = widget.mixerType;

  /// Why this cannot be added yet. Told when the key is used, over the dialog,
  /// so nothing in it moves.
  String? get _problem {
    final addr = _addr.text.trim();
    if (addr.isEmpty) return 'Enter an address first.';
    if (JoinLink.matches(addr) || _mixerType == MixerType.server) return null;
    return _validHost(addr) ? null : 'This is not an address or a name.';
  }

  @override
  void dispose() {
    _addr.dispose();
    _name.dispose();
    super.dispose();
  }

  void _submit() {
    if (_problem case final problem?) {
      showConsoleNotice(
        context,
        ConsoleNotice(problem, icon: Icons.block, problem: true),
      );
      return;
    }
    final addr = _addr.text.trim();
    if (JoinLink.matches(addr)) {
      Navigator.pop(context);
      openedJoinLink.value = addr;
      return;
    }
    if (_mixerType == MixerType.server) {
      Navigator.pop(context);
      widget.onConnectServer?.call(addr);
      return;
    }
    widget.onSubmit(addr, _name.text.trim(), _mixerType);
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    void submit(String _) => _submit();
    Widget field(String label, Widget control) => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceXs,
      children: [
        ConsoleText(
          label,
          role: ConsoleTextRole.controlLabel,
          tone: ConsoleTextTone.muted,
        ),
        control,
      ],
    );
    Widget text(
      String label,
      TextEditingController controller, {
      TextInputType? keyboard,
    }) => Semantics(
      label: label,
      child: TextField(
        controller: controller,
        keyboardType: keyboard,
        autocorrect: false,
        style: consoleTextStyle(context, ConsoleTextRole.controlLabel),
        onSubmitted: submit,
      ),
    );
    return ConsoleDialog(
      title: 'Add mixer manually',
      titleWidget: Row(
        children: [
          const Expanded(
            child: ConsoleText(
              'Add mixer manually',
              role: ConsoleTextRole.dialogTitle,
            ),
          ),
          ConsoleIconButton(
            label: 'Close',
            onPressed: () => Navigator.pop(context),
            child: const Icon(Icons.close),
          ),
        ],
      ),
      insetPadding: const EdgeInsets.all(AppDesign.spaceLg),
      content: SizedBox(
        width: AppDesign.dialogMaxWidth,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceLg,
          children: [
            field(
              'Type',
              ConsoleSelect<MixerType>(
                label: 'Type',
                expand: true,
                maxWidth: double.infinity,
                value: _mixerType,
                options: [
                  for (final type in MixerType.values)
                    if (widget.onConnectServer != null ||
                        type != MixerType.server)
                      (type, type.label),
                ],
                onChanged: (type) => setState(() => _mixerType = type),
              ),
            ),
            field(
              'Address',
              text('Address', _addr, keyboard: TextInputType.url),
            ),
            if (widget.named && _mixerType != MixerType.server)
              field('Name (optional)', text('Name', _name)),
            ConsoleButton(
              label: 'Connect',
              variant: ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.large,
              onPressed: _submit,
            ),
          ],
        ),
      ),
    );
  }
}
