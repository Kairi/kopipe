import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import qs.Commons as Commons

Item {
    id: root

    // Properties injected by Omarchy shell bar host
    property var bar: null
    property var pluginApi: null
    property var widgetConfig: ({})
    property var settings: ({})

    property bool paused: false
    property bool daemonRunning: false
    property bool binaryInstalled: true

    readonly property color fgColor: bar && bar.foreground ? bar.foreground : Commons.Color.foreground
    readonly property string uiFont: bar && bar.fontFamily ? bar.fontFamily : Commons.Style.font.family
    readonly property int iconPx: {
        if (widgetConfig && widgetConfig.iconSize) return widgetConfig.iconSize;
        if (settings && settings.iconSize) return settings.iconSize;
        return 16;
    }

    implicitWidth: iconText.implicitWidth + 10
    implicitHeight: Math.max(24, iconPx + 8)
    Layout.preferredWidth: implicitWidth
    Layout.preferredHeight: implicitHeight
    Layout.alignment: Qt.AlignVCenter

    Process {
        id: statusProc
        command: ["sh", "-c", "command -v kopipe >/dev/null 2>&1 && kopipe status || echo MISSING"]
        stdout: SplitParser {
            onRead: function(data) {
                if (data.indexOf("MISSING") !== -1) {
                    root.binaryInstalled = false;
                    root.daemonRunning = false;
                    root.paused = false;
                } else if (data.indexOf("RUNNING") !== -1) {
                    root.binaryInstalled = true;
                    root.daemonRunning = true;
                    root.paused = false;
                } else if (data.indexOf("PAUSED") !== -1) {
                    root.binaryInstalled = true;
                    root.daemonRunning = true;
                    root.paused = true;
                } else if (data.indexOf("OFFLINE") !== -1 || data.indexOf("RECORDING FAILED") !== -1) {
                    root.binaryInstalled = true;
                    root.daemonRunning = false;
                    root.paused = false;
                }
            }
        }
    }

    function bootstrapInstall() {
        var pluginRoot = Qt.resolvedUrl("../..").toString().replace("file://", "");
        Quickshell.execDetached(["sh", "-c", "cd '" + pluginRoot + "' && bash ./install.sh"]);
        refreshSoon.restart();
    }

    Timer {
        interval: 4000
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: statusProc.running = true
    }

    function runAction(args) {
        Quickshell.execDetached(args);
        refreshSoon.restart();
    }

    Timer {
        id: refreshSoon
        interval: 350
        repeat: false
        onTriggered: statusProc.running = true
    }

    Text {
        id: iconText
        anchors.centerIn: parent
        text: root.paused ? "󰅍" : "󰅌"
        font.family: root.uiFont
        font.pixelSize: root.iconPx
        opacity: root.daemonRunning ? (root.paused ? 0.45 : 1.0) : 0.35
        color: root.fgColor
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.RightButton | Qt.MiddleButton
        cursorShape: Qt.PointingHandCursor
        onClicked: function(mouse) {
            if (!root.binaryInstalled) {
                root.bootstrapInstall();
                return;
            }
            if (mouse.button === Qt.LeftButton) {
                root.runAction(["kopipe", "toggle"]);
            } else if (mouse.button === Qt.RightButton) {
                root.runAction(["kopipe", root.paused ? "resume" : "pause"]);
            } else if (mouse.button === Qt.MiddleButton) {
                root.runAction(["kopipe", "pick-color", "--reopen-ui"]);
            }
        }
    }
}
