// qt6-hello: Gate 4's Qt6 app. A Widgets window with text, a button and an
// image drawn at the device pixel ratio, so a screenshot shows whether Qt
// drew sharply at 150%. It prints its scale so the gate can check it too.
#include <QApplication>
#include <QLabel>
#include <QPainter>
#include <QPixmap>
#include <QPushButton>
#include <QTimer>
#include <QVBoxLayout>
#include <QWidget>
#include <cstdio>

static QPixmap stripes(qreal dpr)
{
    // One-device-pixel stripes: blurred when drawn at the wrong scale.
    QPixmap p(QSize(160, 40) * dpr);
    p.setDevicePixelRatio(dpr);
    p.fill(Qt::white);
    QPainter g(&p);
    g.scale(1 / dpr, 1 / dpr);
    for (int x = 0; x < p.width(); x += 2)
        g.fillRect(x, 0, 1, p.height(), Qt::black);
    return p;
}

int main(int argc, char **argv)
{
    QApplication app(argc, argv);
    QApplication::setApplicationName("qt6-hello");
    QApplication::setDesktopFileName("org.kalpa.QtHello");

    QWidget w;
    w.setWindowTitle("Qt 6 on Kalpa");
    auto *layout = new QVBoxLayout(&w);
    auto *title = new QLabel("<h2>Qt 6 on Kalpa</h2><p>नमस्ते — the quick brown fox.</p>");
    auto *image = new QLabel;
    auto *button = new QPushButton("Close");
    layout->addWidget(title);
    layout->addWidget(image);
    layout->addWidget(button);
    QObject::connect(button, &QPushButton::clicked, &app, &QApplication::quit);
    w.resize(420, 260);
    w.show();

    // The scale is known once the window is on an output.
    QTimer::singleShot(500, [&] {
        const qreal dpr = w.devicePixelRatioF();
        image->setPixmap(stripes(dpr));
        std::printf("qt6-hello: platform %s, device pixel ratio %.2f\n",
                    qPrintable(QGuiApplication::platformName()), dpr);
        std::fflush(stdout);
    });
    return app.exec();
}
