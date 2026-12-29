import 'package:material_ui/material_ui.dart';

import '../core/console_controls.dart';
import '../ui/console.dart';

/// One recorder of a mixer: what it does now, its transport and its settings.
/// The keys keep their places; those that cannot be used now are dimmed.
class ConsoleRecorderPanel extends StatelessWidget {
  const ConsoleRecorderPanel({
    super.key,
    required this.title,
    required this.items,
    required this.value,
    required this.reason,
    required this.onAction,
    required this.detail,
    this.end,
  });

  final String title;
  final List<ConsoleControlItem> items;
  final String Function(ConsoleControlItem item) value;
  final String? Function(ConsoleControlItem item) reason;
  final void Function(ConsoleControlItem item, Object? value) onAction;
  final Widget Function(ConsoleControlItem item) detail;
  final Widget? end;

  static const _symbols = [
    ('stop', 'Stop', Icons.stop),
    ('play', 'Play', Icons.play_arrow),
    ('pause', 'Pause', Icons.pause),
  ];

  /// Wide enough for a thumb, and never a bar across a large window.
  static const double _keys = AppDesign.touchTarget * 10;
  static const double _twoColumns = AppDesign.touchTarget * 16;

  ConsoleControlItem? _role(String role) =>
      items.where((item) => item.role == role).firstOrNull;

  @override
  Widget build(BuildContext context) {
    final state = _role('state');
    final position = _role('position');
    final remaining = _role('remaining');
    final transport = _role('transport');
    final record = _role('record');
    final marker = _role('marker');
    final problem = _role('problem');
    final recording = record?.value == true;
    final details = [
      for (final item in items)
        if (item.role == null && item.kind != ConsoleControlKind.branch) item,
    ];
    final pages = [
      for (final item in items)
        if (item.kind == ConsoleControlKind.branch) item,
    ];
    return ConsoleGroup(
      title: title,
      end: end,
      children: [
        Row(
          spacing: AppDesign.spaceMd,
          children: [
            Expanded(
              child: ConsoleText(
                state == null ? '–' : value(state),
                role: ConsoleTextRole.sectionTitle,
                tone: recording
                    ? ConsoleTextTone.danger
                    : ConsoleTextTone.normal,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            if (position != null)
              ConsoleText(
                value(position),
                role: ConsoleTextRole.parameterValue,
              ),
            if (remaining != null)
              ConsoleText(
                '${value(remaining)} left',
                tone: ConsoleTextTone.muted,
              ),
          ],
        ),
        if (problem != null && value(problem).trim().isNotEmpty)
          ConsoleText(value(problem), tone: ConsoleTextTone.danger),
        Align(
          alignment: Alignment.centerLeft,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: _keys),
            child: Row(
              spacing: AppDesign.spaceSm,
              children: [
                if (transport != null)
                  for (final (key, label, icon) in _symbols)
                    Expanded(child: _transportKey(transport, key, label, icon)),
                if (record != null)
                  Expanded(
                    flex: 2,
                    child: _key(
                      record,
                      label: 'Record',
                      icon: Icons.fiber_manual_record,
                      on: recording,
                      red: true,
                    ),
                  ),
                if (marker != null)
                  Expanded(flex: 2, child: _key(marker, label: 'Marker')),
              ],
            ),
          ),
        ),
        if (details.isNotEmpty)
          LayoutBuilder(
            builder: (context, box) => _rows(
              details,
              box.maxWidth < _twoColumns ? 1 : 2,
              detail,
              AppDesign.spaceXl,
            ),
          ),
        if (pages.isNotEmpty)
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: _keys),
            child: _rows(pages, 2, detail, AppDesign.spaceSm),
          ),
      ],
    );
  }

  Widget _rows(
    List<ConsoleControlItem> items,
    int columns,
    Widget Function(ConsoleControlItem item) build,
    double gap,
  ) => Column(
    spacing: AppDesign.spaceSm,
    children: [
      for (var row = 0; row < items.length; row += columns)
        Row(
          spacing: gap,
          children: [
            for (var i = row; i < row + columns; i++)
              Expanded(
                child: i < items.length
                    ? build(items[i])
                    : const SizedBox.shrink(),
              ),
          ],
        ),
    ],
  );

  Widget _transportKey(
    ConsoleControlItem item,
    String key,
    String label,
    IconData icon,
  ) {
    final blocked =
        reason(item) ??
        (item.choices.any((choice) => choice.value == key)
            ? null
            : 'Not possible now');
    return ConsoleKey(
      label: label,
      glyph: Icon(icon, size: AppDesign.spaceXl),
      height: AppDesign.touchTarget,
      horizontalPadding: 0,
      expand: true,
      on: item.value == key && key != 'stop',
      onPressed: blocked != null ? null : () => onAction(item, key),
      unavailableReason: blocked,
    );
  }

  Widget _key(
    ConsoleControlItem item, {
    required String label,
    IconData? icon,
    bool on = false,
    bool red = false,
  }) => Builder(
    builder: (context) {
      final palette = ConsolePalette.of(context);
      final blocked = reason(item);
      return ConsoleKey(
        label: label,
        icon: icon,
        height: AppDesign.touchTarget,
        horizontalPadding: AppDesign.spaceSm,
        expand: true,
        on: on,
        tone: red ? ConsoleKeyTone.danger : ConsoleKeyTone.neutral,
        foreground: red && !on && blocked == null
            ? palette.readable(palette.mute)
            : null,
        onPressed: blocked != null
            ? null
            : () => onAction(item, item.choices.single.value),
        unavailableReason: blocked,
      );
    },
  );
}
