part of '../settings.dart';

/// Who may connect to the mixer through this computer.
class _SharingDetail extends StatefulWidget {
  const _SharingDetail({required this.store, required this.onAddDevice});
  final JoinHostStore store;
  final VoidCallback? onAddDevice;

  @override
  State<_SharingDetail> createState() => _SharingDetailState();
}

class _SharingDetailState extends State<_SharingDetail> {
  @override
  void initState() {
    super.initState();
    widget.store.watch();
  }

  @override
  void dispose() {
    widget.store.unwatch();
    super.dispose();
  }

  JoinHostStore get store => widget.store;

  /// A new password, or none, removes every joined device.
  Future<void> _password(String password) async {
    if (store.access?.clients.isNotEmpty ?? false) {
      final ok = await showConsoleConfirmation(
        context,
        title: password.isEmpty ? 'Remove password?' : 'Set password?',
        message: 'Every joined device is removed and has to join again.',
        confirmLabel: password.isEmpty ? 'Remove' : 'Set password',
        danger: true,
      );
      if (ok != true || !mounted) return;
    }
    await store.setPassword(password);
  }

  Future<void> _typePassword() async {
    final typed = await showConsoleTextInput(
      context,
      title: 'Password',
      confirmLabel: 'Set',
      obscure: true,
      validate: (value) => value.isEmpty ? 'Type a password.' : null,
    );
    if (typed != null && mounted) await _password(typed);
  }

  Future<void> _copy(String address) async {
    await Clipboard.setData(ClipboardData(text: address));
    if (mounted) InlineFeedbackScope.show(context, 'Address copied');
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      final view = store.access;
      final read = view != null;
      final waiting = !read ? 'Not read yet' : null;
      final noBrowser = store.webReason;
      final address = store.webAddress;
      final port = store.appPort;
      final problem = store.error ?? store.appProblem ?? store.webProblem;
      void change(Future<void> Function() action) {
        if (!store.busy) unawaited(action());
      }

      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceMd,
        children: [
          if (problem != null)
            ConsoleSections(
              children: [
                ConsolePanelNote(
                  problem,
                  icon: Icons.warning_amber_rounded,
                  tone: ConsoleTextTone.warning,
                ),
              ],
            ),
          ConsoleForm(
            sections: [
              ConsoleFormSection('This computer', [
                _Line(
                  'OpenFader apps',
                  on: store.appAccess,
                  value: port == null ? '' : 'Port $port',
                  unavailableReason: waiting,
                  onTap: (_) => change(
                    store.appAccess
                        ? store.stopAppAccess
                        : store.startAppAccess,
                  ),
                ),
                _Line(
                  'Web browsers',
                  on: address != null,
                  unavailableReason: waiting ?? noBrowser,
                  onTap: (_) => change(
                    address != null
                        ? store.stopWebAccess
                        : store.startWebAccess,
                  ),
                ),
                if (address != null)
                  _Line(
                    'Address',
                    semanticLabel: 'Copy browser address',
                    value: address,
                    icon: Icons.copy,
                    onTap: (_) => _copy(address),
                  ),
                _Line(
                  'Password',
                  value: !read
                      ? ''
                      : store.passwordRequired
                      ? 'Set'
                      : 'None',
                  icon: Icons.edit_outlined,
                  unavailableReason: waiting,
                  onTap: (_) => _typePassword(),
                ),
                if (store.passwordRequired)
                  _Line(
                    'Remove password',
                    danger: true,
                    onTap: (_) => _password(''),
                  ),
              ]),
              ConsoleFormSection('Devices', [
                if (widget.onAddDevice case final add?)
                  _Line('Add device', icon: Icons.qr_code_2, onTap: (_) => add()),
                if (view != null) ...[
                  _choice<RemoteRole>(
                    view.persistent ? 'New devices' : 'New until next start',
                    view.defaultRole,
                    [
                      for (final role in const [
                        RemoteRole.readOnly,
                        RemoteRole.full,
                      ])
                        (role, role.label),
                    ],
                    (role) => RemoteClientAccess.chooseDefault(
                      context,
                      view,
                      role,
                      store.applyAccess,
                    ),
                  ),
                  RemoteClientAccess(
                    view: view,
                    busy: store.busy,
                    section: true,
                    newDevices: false,
                    onApply: store.applyAccess,
                    onRevoke: store.removeDevice,
                  ),
                ],
              ]),
            ],
          ),
        ],
      );
    },
  );
}
