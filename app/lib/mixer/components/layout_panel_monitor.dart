part of 'layout_panel.dart';

/// Which channels a musician sees in the open mix. A tap shows or hides one.
Future<void> showMonitorChannels(
  BuildContext anchor,
  MixerController controller,
) => showAnchoredPopover<void>(
  anchor,
  (_) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final options = controller.monitorOptions;
      Widget all(String label, bool on) => ConsoleButton(
        label: label,
        size: ConsoleButtonSize.compact,
        variant: ConsoleButtonVariant.quiet,
        onPressed: options.every((option) => option.shown == on)
            ? null
            : () => controller.showMonitorSources([
                for (final option in options) option.channel.key,
              ], on),
      );
      return SingleChildScrollView(
        primary: false,
        padding: AppDesign.panelPadding,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _Heading(
              'Channels you see',
              actions: [all('All', true), all('None', false)],
            ),
            _Tiles(
              least: AppDesign.touchTarget + AppDesign.spaceLg,
              children: [
                for (final (:channel, :shown) in options)
                  _ChannelTile(
                    channel,
                    on: shown,
                    onTap: () =>
                        controller.showMonitorSources([channel.key], !shown),
                  ),
              ],
            ),
          ],
        ),
      );
    },
  ),
);

/// Opens [showMonitorChannels]. Marked while a channel is hidden.
class MonitorChannelsButton extends StatelessWidget {
  final MixerController controller;
  const MonitorChannelsButton(this.controller, {super.key});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final locked = controller.store.accessLocked;
      final some = controller.monitorOptions.any((option) => !option.shown);
      final p = ConsolePalette.of(context);
      return ConsoleIconButton(
        label: locked ? '$_label. $_reason' : _label,
        filled: true,
        selected: some,
        onPressed: () => locked
            ? showConsoleNotice(
                context,
                const ConsoleNotice(_reason, icon: Icons.lock),
              )
            : showMonitorChannels(context, controller),
        child: Opacity(
          opacity: locked ? p.dimmed(.4) : 1,
          child: Icon(
            some ? Icons.visibility_off_outlined : Icons.visibility_outlined,
            size: AppDesign.iconSize,
            color: locked ? p.disabledText : p.mutedText,
          ),
        ),
      );
    },
  );

  static const _label = 'Choose channels';
  static const _reason = 'The limits of this device are locked.';
}
