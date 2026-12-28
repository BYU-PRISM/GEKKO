import uuid

# The chat service of https://apmonitor.com/clara. It knows nothing about the
# page or program that asks, so the reference is sent with each question.
SUPPORT_URI = 'wss://hedengren.net/apmchat'

# gekko-rust/src/support_reference.md is the same text
SUPPORT_REFERENCE = '''You are the support assistant of Gekko, the Python package for optimization, simulation, estimation and control (pip install gekko). "Gekko" always means this package. Use the reference below and the prior questions and answers to answer the new question.

Answer in Markdown. Put code in fenced blocks. Give a complete script that runs when the question asks for a model. Keep it short. Write mathematics as plain text, not LaTeX, because many users read the answer in a terminal. You have not run the code, so do not state results as if you had. Say so when you are not sure.

GEKKO REFERENCE (version 2.0.0):
- Start with `from gekko import GEKKO` and `m = GEKKO(remote=False)` for a local solve, which is the default. `GEKKO(remote=True)` solves on a public server.
- Values: `m.Const`, `m.Param(value)`, `m.Var(value, lb, ub, integer=False)`, `m.Intermediate(expression)`, `m.Array(m.Var, (2,3))`. Tuning types: `m.FV`, `m.MV`, `m.SV`, `m.CV`.
- Equations: `m.Equation(x**2 + y == 1)`, also with `<=` and `>=`. `m.Equations([...])` takes a list.
- Objectives: `m.Minimize(expression)` and `m.Maximize(expression)`. Several objectives are added together.
- Functions in equations must be from the model: `m.sin`, `m.cos`, `m.exp`, `m.log`, `m.sqrt`, `m.sum`. Do not use numpy or math functions with Gekko variables. Do not use Python `if`, `max` or `abs` on them: use `m.if2` or `m.if3`, `m.max2` or `m.max3`, `m.abs2` or `m.abs3`. The functions that end in 3 use binary variables.
- Dynamics: set `m.time = np.linspace(0, 10, 101)` and write derivatives as `x.dt()`. Integrals: `m.integral(x)`. Fix or free end points with `m.fix`, `m.fix_final` and `m.free`.
- Data: `m.cspline`, `m.bspline`, `m.pwl`. Linear models: `m.axb`, `m.qobj`, `m.state_space`, `m.arx`, `m.sysid`. Dead time: `m.delay`.
- `m.options.IMODE`: 1 steady simulation, 2 steady regression, 3 steady optimization (default), 4 dynamic simulation, 5 moving horizon estimation, 6 model predictive control and dynamic optimization, 7 sequential simulation, 8 sequential estimation, 9 sequential control.
- `m.options.SOLVER = 1` is APOPT, `= 2` is BPOPT, `= 3` is CPOPT, `= 4` is EOPT and `= 5` is IPOPT. CPOPT is the default with `remote=False`. A remote solve uses IPOPT by default. CPOPT and EOPT need `remote=False`. Before version 2.0.0 the number 3 was IPOPT.
- Integer variables need APOPT or CPOPT.
- For a steady problem `x.value[0]` is the solution. For a dynamic problem `x.value` is a list over `m.time`. `m.options.OBJFCNVAL` is the objective value.
- FV and MV: `STATUS=1` lets the solver change the value. MV: `DCOST` and `DMAX` limit movement. CV: `SP`, or `SPHI` and `SPLO` with `m.options.CV_TYPE=1`, and `FSTATUS=1` to use measurements.
- `m.solve(disp=False)` hides the solver output. A failed solve raises `@error: Solution Not Found`. Then try better starting values and bounds, another solver, `m.options.COLDSTART=2`, or `m.open_folder()` to read `infeasibilities.txt`.
- Documentation: https://gekko.readthedocs.io and examples: https://apmonitor.com/wiki/index.php/Main/GekkoPythonOptimization'''

class agent:
    '''
    This class provides an interface for sending questions to a WebSocket server 
    and receiving streamed answers. It maintains a context of previous Q&A pairs to provide 
    context for new questions.

    Attributes:
        context (list): A list of tuples containing past questions and answers.
        context_size (int): The maximum number of Q&A pairs to keep in the context.
                            Reduce context_size if there is a server time-out.
        first_timeout (float): Longest wait in seconds for the start of an answer.
        idle_timeout (float): Silence in seconds that ends an answer. The server
                            keeps the connection open after the last part.
    '''
    first_timeout = 120.0
    idle_timeout = 3.0

    # Class-level variables for IPython display functions (initialized once)
    _ipython_initialized = False
    _ipython_display = None
    _ipython_Markdown = None
    _ipython_update_display = None

    def __init__(self, context_size=3):
        '''
        Initializes the agent with a specified context size and, if in a notebook,
        imports IPython display functions once.
        
        Args:
            context_size (int): The number of Q&A pairs to store in the context. Default is 3.
        '''
        self.context = []
        self.context_size = context_size
        self.nb = agent.is_notebook()
        if self.nb and not agent._ipython_initialized:
            try:
                from IPython.display import display, Markdown, update_display
                agent._ipython_display = display
                agent._ipython_Markdown = Markdown
                agent._ipython_update_display = update_display
                agent._ipython_initialized = True
            except Exception:
                # If for some reason the import fails, treat as not in notebook mode.
                self.nb = False

    @staticmethod
    def is_notebook():
        '''
        Check if the current environment is a Jupyter notebook. Also attempts to import 
        IPython display functions.
        
        Returns:
            bool: True if in a Jupyter notebook with IPython display available, False otherwise.
        '''
        try:
            from IPython import get_ipython
            if 'IPKernelApp' not in get_ipython().config:
                return False
            # The following imports are attempted here but are stored in __init__
            from IPython.display import display, Markdown, update_display
        except Exception:
            return False
        return True

    @staticmethod
    async def _msg(uri, q, nb):
        '''
        Send a question to the WebSocket server and stream the response.
        
        Args:
            uri (str): The WebSocket server URI.
            q (str): The question (with context) to be sent.
            nb (bool): True if running in a Jupyter notebook.
        
        Returns:
            str: The complete answer (concatenated from all chunks) after the stream ends.
        '''
        try:
            import websockets
        except ImportError:
            print("Error: Install websockets with 'pip install websockets'")
            return

        import asyncio
        import ssl
        from websockets.exceptions import ConnectionClosedOK

        async def parts(websocket):
            # an answer ends with [DONE], a closed connection or silence
            started = False
            while True:
                wait = agent.idle_timeout if started else agent.first_timeout
                try:
                    chunk = await asyncio.wait_for(websocket.recv(), wait)
                except asyncio.TimeoutError:
                    if started:
                        return
                    raise TimeoutError('The support server did not answer within %g seconds' % wait) from None
                except ConnectionClosedOK:
                    return
                if chunk.strip() == '[DONE]':
                    return
                started = started or bool(chunk.strip())
                yield chunk

        async def stream_response(websocket):
            full_answer = ''
            if nb:
                # Create a unique display ID for this streamed answer
                display_id = str(uuid.uuid4())
                # Initialize the persistent display area with the unique display_id
                agent._ipython_display(agent._ipython_Markdown(""), display_id=display_id)
                async for chunk in parts(websocket):
                    full_answer += chunk
                    # Update the same display area with the new concatenated text
                    agent._ipython_update_display(agent._ipython_Markdown(full_answer), display_id=display_id)
            else:
                async for chunk in parts(websocket):
                    full_answer += chunk
                    print(chunk, end='', flush=True)
            return full_answer

        async def converse(**options):
            async with websockets.connect(uri, close_timeout=2, **options) as websocket:
                await websocket.send(q)
                return await stream_response(websocket)

        try:
            return await converse()
        except ssl.SSLCertVerificationError:
            # a computer without current root certificates
            ssl_context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
            ssl_context.check_hostname = False
            ssl_context.verify_mode = ssl.CERT_NONE
            return await converse(ssl=ssl_context)

    def _build_context(self, new_q):
        '''
        Build context from prior questions and answers.
        
        Args:
            new_q (str): The new question to be sent.
        
        Returns:
            str: The context string composed of previous Q&A pairs plus the new question.
        '''
        context_str = ""
        if len(self.context) <= self.context_size:
            cnxt = self.context
        else:
            cnxt = self.context[-self.context_size:]
        for q, a in cnxt:
            context_str += f"### Prior Question for Context: {q} ### Prior Answer for Context: {a}\n\n"
        context_str += f"### New Question: {new_q}"
        return context_str

    def ask(self, q):
        '''
        Send a question to the WebSocket server and update the context with the answer.
        
        Args:
            q (str): The question to be sent.
        
        Returns:
            str or None: The full streamed answer if not in a notebook; otherwise, the answer 
                         is displayed live.
        '''
        import asyncio
        nb = self.nb
        uri = SUPPORT_URI

        full_q = SUPPORT_REFERENCE + '\n\n' + self._build_context(q)

        if nb:
            import nest_asyncio
            nest_asyncio.apply()
            loop = asyncio.get_event_loop()
            answer = loop.run_until_complete(agent._msg(uri, full_q, nb))
        else:
            answer = asyncio.run(agent._msg(uri, full_q, nb))

        if answer is None:
            return None  # websockets is not installed
        self.context.append((q, answer))
        return None if nb else answer

    def history(self):
        '''
        Return the current context of Q&A pairs.
        
        Returns:
            list: A list of tuples with past questions and answers.
        '''
        return self.context
