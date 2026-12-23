part of 'local_group.dart';

class _GroupLevels extends StatefulWidget {
  final LocalGroupCapture capture;
  final LocalGroupReceipt? receipt;
  final bool busy;
  final void Function(LocalGroupCapture, int?) onApply;
  final ValueChanged<bool> finish;

  const _GroupLevels({
    super.key,
    required this.capture,
    required this.receipt,
    required this.busy,
    required this.onApply,
    required this.finish,
  });

  @override
  State<_GroupLevels> createState() => _GroupLevelsState();
}

class _GroupLevelsState extends State<_GroupLevels> {
  LocalGroupCapture get capture => widget.capture;
  int? choice;
  late bool mute = capture.moves.isEmpty && capture.canMute;
  bool dragging = false;
  late final zero = capture.moves.where((v) => v.offsetDb < 0).length;

  int? _choice(int index) => index == zero
      ? null
      : index > zero
      ? index - 1
      : index;
  String _amount(int? index) {
    if (index == null) return '0 dB';
    final db = capture.moves[index].offsetDb;
    return '${db < 0 ? '−' : '+'}${db.abs().toStringAsFixed(2)} dB';
  }

  // The only selectable positions are provider choices plus neutral.
  // Dragging and releasing only change the preview.
  Widget _adjust(ConsolePalette colors) {
    final selected = choice;
    final position = selected == null
        ? zero
        : selected >= zero
        ? selected + 1
        : selected;
    final enabled = !dragging && (mute || selected != null);
    final count = capture.members.where((m) => !m.muted).length;
    final label = mute
        ? (count == 1 ? 'Mute 1 input' : 'Mute $count inputs')
        : selected == null
        ? 'Move inputs'
        : 'Move inputs ${_amount(selected)}';
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (capture.moves.isNotEmpty)
          Row(
            children: [
              if (capture.canMute)
                ConsoleIconButton(
                  label: 'Preview input mute on all mixes',
                  selected: mute,
                  onPressed: dragging
                      ? null
                      : () => setState(() {
                          mute = !mute;
                          choice = null;
                        }),
                  child: Icon(
                    Icons.volume_off_outlined,
                    size: 20,
                    color: mute ? colors.readable(colors.mute) : colors.mutedText,
                  ),
                ),
              Expanded(
                child: Semantics(
                  label: 'Preview input levels and post-fader sends',
                  child: Slider(
                    value: position.toDouble(),
                    max: capture.moves.length.toDouble(),
                    divisions: capture.moves.length,
                    label: _amount(selected),
                    semanticFormatterCallback: (v) => _amount(_choice(v.round())),
                    activeColor: mute ? colors.mutedText : colors.accent,
                    inactiveColor: colors.control,
                    onChangeStart: (_) => setState(() => dragging = true),
                    onChanged: (v) => setState(() {
                      mute = false;
                      choice = _choice(v.round());
                    }),
                    onChangeEnd: (_) => setState(() => dragging = false),
                  ),
                ),
              ),
            ],
          ),
        SizedBox(
          width: double.infinity,
          child: ConsoleButton(
            key: ValueKey((capture, mute, selected)),
            label: label,
            variant: !enabled ? ConsoleButtonVariant.secondary : mute ? ConsoleButtonVariant.destructive : ConsoleButtonVariant.primary,
            onPressed: !enabled
                ? null
                : () {
                    if (!widget.busy && !dragging && choice == selected && (mute || selected != null)) {
                      widget.onApply(capture, selected);
                    }
                  },
          ),
        ),
      ],
    );
  }

  Widget _member(int index, ConsolePalette colors) {
    final row = capture.members[index], verified = widget.receipt?.members[index];
    final to = verified?.fader ?? (choice == null ? row.fader : capture.moves[choice!].levels[index]);
    final muted = verified?.muted ?? (mute || row.muted);
    final moved = to != row.fader;
    final newlyMuted = muted && !row.muted;
    final accent = newlyMuted
        ? colors.readable(colors.mute)
        : moved
        ? colors.accent
        : colors.text;
    final title = capture.menu.label(
      row.key,
      observed: {row.key: row.name.trim().isEmpty ? row.source : row.name},
    );
    return Semantics(
      label: '$title, ${row.source}${row.muted ? ', muted' : ''}',
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              children: [
                if (capture.menu.pair(row.key) != null)
                  Padding(
                    padding: const EdgeInsets.only(right: 5),
                    child: Icon(Icons.link, size: 16, color: colors.accent, semanticLabel: 'Linked'),
                  ),
                if (row.muted)
                  Padding(
                    padding: const EdgeInsets.only(right: 5),
                    child: Icon(Icons.volume_off_outlined, size: 16, color: colors.readable(colors.mute)),
                  ),
                Expanded(
                  flex: moved ? 2 : 3,
                  child: ExcludeSemantics(
                    child: Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: mixerType(context, 14),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Flexible(
                  flex: moved ? 3 : 2,
                  child: Align(
                    alignment: Alignment.centerRight,
                    child: FittedBox(
                      fit: BoxFit.scaleDown,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            row.fader.label,
                            style: mixerType(
                              context,
                              13,
                              color: moved || newlyMuted ? colors.mutedText : colors.text,
                            ),
                          ),
                          if (moved || newlyMuted) ...[
                            Padding(
                              padding: const EdgeInsets.symmetric(horizontal: 5),
                              child: Icon(
                                Icons.arrow_forward,
                                size: 14,
                                color: colors.mutedText,
                                semanticLabel: 'to',
                              ),
                            ),
                            if (newlyMuted)
                              Icon(Icons.volume_off, size: 17, color: accent, semanticLabel: 'Muted')
                            else
                              Text(
                                to.label,
                                style: mixerType(context, 14, weight: FontWeight.w600, color: accent),
                              ),
                          ],
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 7),
            SizedBox(
              height: 5,
              child: LayoutBuilder(
                builder: (context, bounds) {
                  final width = bounds.maxWidth;
                  final before = row.fader.value * width, after = to.value * width;
                  return Stack(
                    children: [
                      Positioned.fill(child: ColoredBox(color: colors.control)),
                      Positioned(
                        left: 0,
                        top: 0,
                        bottom: 0,
                        width: after,
                        child: ColoredBox(color: muted ? colors.mutedText : colors.accent),
                      ),
                      if (moved)
                        Positioned(
                          left: math.min(before, after),
                          width: (after - before).abs(),
                          top: 0,
                          bottom: 0,
                          child: ColoredBox(color: after < before ? colors.amber : colors.accent),
                        ),
                      if (moved)
                        Positioned(
                          left: (before - 1).clamp(0.0, math.max(0.0, width - 2)),
                          top: 0,
                          bottom: 0,
                          width: 2,
                          child: ColoredBox(color: colors.text),
                        ),
                    ],
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = ConsolePalette.of(context), receipt = widget.receipt;
    return Column(
      children: [
        Expanded(
          child: ConsoleMoreBelow(child: ListView.builder(
            padding: const EdgeInsets.symmetric(vertical: 6),
            itemCount: capture.members.length,
            itemBuilder: (_, index) => _member(index, colors),
          )),
        ),
        if (!widget.busy)
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 2, 12, 12),
            child: receipt == null
                ? _adjust(colors)
                : Row(
                    children: [
                      Expanded(
                        child: ConsoleButton(
                          label: 'Restore',
                          icon: Icons.undo,
                          onPressed: () => widget.finish(true),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: ConsoleButton(
                          label: 'Keep',
                          variant: ConsoleButtonVariant.primary,
                          onPressed: () => widget.finish(false),
                        ),
                      ),
                    ],
                  ),
          ),
      ],
    );
  }
}
